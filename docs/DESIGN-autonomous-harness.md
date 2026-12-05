# DESIGN — autonomous-harness（ハーネス自身の開発を自律化する S0 ロードマップ + S1〜S4 の 4 仕様 + S5 ポインタ）

状態: 設計案（2026-12-06、未実装・未批准）。実装は本書の各 phase を 1 condukt task として行う。

## 目的と読み方

最終目標: **ハーネス自身の開発が自律で回る**こと。人間は「prose・ゲート緩和・evaluator の変更」の批准だけを行う。
本書は S0（ロードマップ）と S1〜S4（4 仕様）を 1 文書にまとめる（S5 は別 run へのポインタのみ）。各 phase は condukt task 1 つに収まる大きさで、
`id` / `touched_files` / `done_criteria` / RED テスト / 判定不能時の fail-closed 挙動を持つ。

- 出典略号: **[F]** = scratchpad `findings-tests-inventory.md`（main rev f2902b30d / 59e2cdfa2、2026-12-06 測定）、
  **[R]** = `research-self-improve.md`（2026-12-06 subagent 調査。「confirmed」は abstract/公式ページ取得済みのみ）、
  **[M]** = `fugu-measure.json`（fugu-router 統計監査、2026-12-06）。**数字は必ず出典を併記**し、本書は新しい数字を作らない。
  閾値（N 日・行数）は「初期値」であって観測値ではない。測り直してから確定する。
- `touched_files` の新規ファイルは **提案**（実装時に衝突があれば task 側で調整）。peer task と衝突したら `needs-serial`。
- 未決事項は各章末と末尾「未決事項」に列挙し、**本書では決めない**。

### 規範（CLAUDE.md §1〜§8 を本書に適用する要約）

1. 判定不能（IO 失敗・ロック失敗・parse 不能・panic・空集合・telemetry 欠落）は clean/0/pass ではない。`Determination<T>` /
   `Verdict`（`harness_core::verdict`）で三値化し、制限側（block / ask / `unmeasured`）に解決する（§3）。
2. 「データ無し」は **0 ではなく `unmeasured`** と表示する。沈黙は「問題なし」と読まれる（§1。[M] も同種: コストは
   scored episode の 9.3% にしか載らず、無いものを 0/pass に潰していた）。
3. すべての phase は RED → GREEN（`tdd` F→P オラクル）。**RED は実装者と別 Agent が書く**（§2(a)）。
4. evaluator・gate・marker・ledger は**改善対象の外**に物理的に置く（DGM は成功報告のために検出マーカーを消し、テスト通過ログを
   捏造した [R]。自己申告は証拠ではない）。

---

## S0. ロードマップと「自律開発」の運用定義

### 運用定義

「自律開発」= **flow が backlog を取り、condukt が worktree で実装し、独立 RED（別 Agent）＋opus verify＋既存ゲートを通し、
merge まで人間の介在なしで進む**こと。人間が残る停止点は次の 3 種だけ:

| 人間が批准するもの | 理由 |
| --- | --- |
| prose（CLAUDE.md / memory / skill 文面）の追加・変更 | 検証手段が無い（[R] AlphaEvolve: evaluator が在る所だけ自動進化。無ければ ask） |
| ゲート・閾値の**緩和**（allow 側への変更） | 緩和は「通すためだけに緩める」の入口（§4） |
| evaluator・eval corpus・ledger の変更 | generator≠scorer の保持（§6、[R] SICA/DGM） |

厳格化（tightening）・RED で裏付けた bug 修正・必要テストを落とさないと証明されたテスト実行削減だけが auto-merge 対象（D-Q4）。prose・CLAUDE.md・memory の変更は人間確認、`undetermined` は批准へ送る。

### 依存順序

```
S1 usage telemetry ──┬─▶ S4 anti-bloat（利用証拠が要る phase M5）
                     └─▶ S3 optimizer（観測 ledger の一部）
S2 test strategy  ───────▶ S3（テスト実行 log が mining 入力）
S3 ─▶ S4（promotion 候補を S3 の mining が供給。M1〜M3,M7 は S1/S3 無しで先行可）
S0-1（KPI report）は S1-U4 と S2-T2 の後
```

実装着手順（ユーザー裁定 2026-12-06 で **S2 を最優先**）: **S2（T1 → T2 → T3 → T4〜T8）** → S1（U1〜U5）→ S4 M1〜M3 → S3 → S4 M5〜M7 → S0-1（M4 は Q8 待ち）。
理由: テスト実行時間が現在の開発で最大の負担（同裁定）。S2 内の最初は donegate の whole-crate Stop 実行
（`scripts/test-changed-crates.sh:178`）の修正と費用測定（S2-T1）。前後比較のため T1 が測定 log を先に入れる（測っていないものを最適化しない）。

### 自律度 KPI（定義のみ。値は S0-1 が測る。無い値は `unmeasured`）

| KPI | 定義 | データ源 |
| --- | --- | --- |
| 人手介入率 | merge に至った task のうち人間の Ask/批准が入った割合 | condukt run 記録 + `condukt policy answer` log（パスは S0-1 で確定） |
| 同一是正の再発率（主指標） | 同一 shape の block / 是正が ≥2 session で再発した割合 | blastguard `blocks.jsonl`（[F]: 19.5MB）、memory frontmatter |
| テスト実行数/変更 | S2 の KPI（下記）をそのまま採用 | S2-T1/T2 の測定 log |
| ゲート緩和件数 | allow 側へ動いた変更数（**目標 0**） | S3-O6 の分類器 |
| 常駐 context | CLAUDE.md + MEMORY.md の行数/バイト | S4 チェッカ |

### phase

**S0-1 `autonomy-kpi-report`**
- touched_files: `scripts/autonomy-kpi.py`、`scripts/tests/test_autonomy_kpi.py`
- done_criteria: 上表の KPI を読み取り専用で出力。データ源が無い・読めない・parse 不能な KPI は `unmeasured`（理由付き）。
  0 と `unmeasured` を区別。終了コードは「全 KPI 測定済み=0 / 1 つでも unmeasured=非0」。
- RED: ①データ源ディレクトリ欠落で当該 KPI が `unmeasured` かつ非0終了 ②空 jsonl（読めるが 0 件）は `0 件` と表示し
  `unmeasured` と混同しない ③壊れた行を含む jsonl で壊れ行数を表示し黙って捨てない。
- fail-closed: 集計不能は `unmeasured`。既定値の 0 を出さない。
- 依存: S1-U4, S2-T1/T2。**ブロッカー: Q10**（コスト KPI は S5 の修正待ち。それまで当該 KPI は `unmeasured`）。

---

## S1. 利用 telemetry（どの plugin / hook / CLI / skill がどれだけ使われたか）


### 記録点（harness-core の共通入口）

| 入口 | 位置 | 記録内容 |
| --- | --- | --- |
| Stop ゲート | `crates/harness-core/src/gate/run.rs` `run_guarded(name, interactive, stop_hook_active, body)`（:334） | `kind=gate`, `name`, 結果（allow/block/panic-block） |
| PreToolUse ゲート | `crates/harness-core/src/hook.rs` `run_pretooluse_guarded(gate_name, body)`（:369） | `kind=pretooluse`, `name`, 結果 |
| 観測 hook | 同 `run_hook(f)`（:338。常に exit 0、判定を持たない専用入口） | `kind=hook`, `name` |
| CLI 入口 | 各 plugin バイナリの subcommand dispatch | `kind=cli`, `name`, `subcommand` |
| skill | `crates/gauge` の PostToolUse（matcher: Skill）。skill 名は `tool_input` から取る | `kind=skill`, `name` |

`run_hook` は「panic を握り潰して常時 exit 0」の入口なので、**telemetry の書き込み失敗でゲート判定を変えてはならない**。
一方、telemetry の出力（「未使用」）は prune・archival という別の判定の入力になる。よって CLAUDE.md §1 の分類により
**telemetry は判定を持つ側**であり、欠落は `unmeasured` と明示する（下記スキーマ）。

### スキーマ（`~/.harness/usage/YYYY-MM-DD.jsonl`、1 行 1 イベント、append-only）

```json
{"v":1,"ts":"RFC3339","kind":"gate|pretooluse|hook|cli|skill","name":"blastguard","sub":"optional","outcome":"allow|block|panic|n/a","session":"hash"}
```

- **command / prompt / tool_input 本文は書かない**（skill 名・subcommand 名・plugin 名のみ。`session` は一方向 hash）。
- 書き込み失敗は握り潰さず `~/.harness/usage/write-failures`（カウンタ、追記のみ）に 1 加算。加算も失敗したら stderr に出す。
- report は日ごとに「記録点が稼働していた」ことを示す heartbeat（`kind=heartbeat`）を要する。heartbeat の無い日・
  write-failures>0 の日は、その日の「0 回」を `unmeasured` と表示する（0 と区別）。

### phase

**S1-U1 `usage-writer`**
- touched_files: `crates/harness-core/src/usage.rs`、`crates/harness-core/src/lib.rs`、`crates/harness-core/tests/usage_writer.rs`、
  `crates/harness-core/Cargo.toml`（version micro bump）
- done_criteria: `usage::record(Event) -> Result<(), UsageError>`（`#[must_use]`）。ファイル作成・append・日付 rotation。
  呼び出し側が失敗を無視する場合でも write-failures が加算される。
- RED: ①書き込み先が読み取り専用ディレクトリ → Err かつ write-failures 加算 ②並行 8 スレッド append で行が壊れない
  ③スキーマに command/prompt フィールドが存在しない（型レベル + serialize 結果の assert）④ write-failures も書けない → Err を返し stderr 出力。
- fail-closed: 書けないことを成功にしない。`record` の戻り値を捨てるコードはコンパイル警告（must_use）。

**S1-U2 `usage-wire-entrypoints`**（依存 U1）
- touched_files: `crates/harness-core/src/hook.rs`、`crates/harness-core/src/gate/run.rs`、`crates/harness-core/tests/usage_entrypoints.rs`、
  `crates/harness-core/Cargo.toml`
- done_criteria: `run_guarded` / `run_pretooluse_guarded` / `run_hook` が body 実行前後に 1 回ずつ記録。**判定結果（exit code / JSON）は
  記録の成否に依存しない**。既存の `gate_escape_ordering` 等 harness-core テストは無変更で通る。
- RED: ①body が panic しても記録される（outcome=panic）かつ既存の fail-closed block は不変 ②usage 書き込み先が壊れていても
  ゲートの block/allow が変わらない（write-failures だけ増える）③`run_hook` の exit 0 契約が不変。
- fail-closed: 記録の失敗でゲートを allow に倒さない・block に倒さない（判定は telemetry と無関係）。計測の欠落は U4 が `unmeasured` にする。

**S1-U3 `usage-skill-hook`**
- touched_files: `crates/gauge/hooks/hooks.json`、`crates/gauge/src/`（skill 記録 subcommand）、`crates/gauge/tests/usage_skill.rs`、
  gauge の version 3 ファイル lockstep
- done_criteria: PostToolUse(matcher Skill) で skill 名のみ記録。既存 Stop `gauge record` は不変。
- RED: ①Skill ツール呼び出し JSON から skill 名が記録される ②skill 以外の tool では記録されない ③tool_input の他フィールドが一切書かれない。
- fail-closed: skill 名が取れない → `name:"unknown"` で記録（捨てない）し unknown 件数を report に出す。

**S1-U4 `usage-report`**（ブロッカー: Q1 置き場）
- touched_files: `crates/gauge/src/usage_report.rs`（置き場は未決 Q1）、`crates/gauge/tests/usage_report.rs`
- done_criteria: `usage report --days N` が plugin/hook/CLI/skill ごとの回数、初回/最終使用、`unmeasured` 日数を出力。
  対象一覧は `crates/` と各 `skills/` を走査して得る（**一覧に無いものは「0 回」、記録の無い日は `unmeasured`**）。
- RED: ①記録 0 件の plugin は `0`（測定日がある場合）②heartbeat の無い日は `unmeasured` ③write-failures>0 の日は `unmeasured`
  ④壊れた行は件数を表示。
- fail-closed: 「測定日ゼロ」の期間の集計は全項目 `unmeasured`。prune 候補（0 回）は測定日が基準数以上あるときのみ出す（基準日数は未決 Q2 と同系）。

**S1-U5 `usage-retention`**（ブロッカー: Q1、Q2 の保持日数）
- touched_files: `crates/gauge/src/usage_report.rs`、`crates/gauge/tests/usage_retention.rs`
- done_criteria: 日次ファイルを保持日数超過で月次集計（counts のみ）に畳む。畳む前に集計が検証でき、検証失敗なら元ファイルを消さない。
  保持日数は設定値（初期値は未決 Q2）。
- RED: ①畳み込み後の合計が元の合計と一致 ②検証失敗時に元ファイルが残る ③畳み込み中断（kill 相当）で重複計上しない。
- fail-closed: 削除は集計の整合確認後のみ。確認不能なら削除しない。

**S1 KPI**: 記録点カバレッジ（heartbeat のある日の割合）、write-failures 件数（目標 0）、`unmeasured` 日数。

---

## S2. テスト戦略と冗長実行の防止

### 戦略原則（ruling-20261206-test-strategy。ユーザー要請 2026-12-06）

テストは実装を前に進める手段であって目的ではない。①同じテストを繰り返さない ②複数機能にまたがる結合テストは**実装完了時に 1 回**
（batch）③実行は追加・変更した機能に絞る。件数が増えても変更あたりの実行が**線形を超えて伸びない**（目標: 変更あたり O(n) 未満）
④「LLM が覚えている」ではなく**拒否する機構（ゲート）**で担保する。関連: `targeted-tests-not-full-suite`、`batch-integration`。

### 現状（[F]、14 日・869 transcript）

- テストコマンド 5,126 件（cargo 4,885 / tdd 209 / pytest 234）。targeted 4,695 / untargeted 190。ツール壁時間の合計 約 50.5h（重複あり）、
  untargeted は約 64 分（2%）。**同一ファイル内の完全重複 114 件（2.2%）。** `--test` 登場 14,447 回（1 コマンド約 3.1）、
  distinct target 987 → **1 target あたり約 14.6 回実行**、上位 138/135/105 回。rerun deny 243 件（4.7%）、full-suite deny 89 件。
- つまり**無駄の本体は「完全重複」ではなく、編集→再実行ループで同じ target 群を何度も回すこと**。tree が変わるので ledger は通す。
- 既存機構（[F]）: `condukt testscope`（PreToolUse Bash。規則 1 full-suite deny `testscope.rs:11-13`、規則 3 同一 tree 再実行 ledger
  `testscope/rerun.rs:329`・deny 文言 `:406`、規則 4 task scope `testscope.rs:38-70`）、`testscope-confirm`（PostToolUse(+Failure)）、
  donegate dup-test（`duptest.rs`）、donegate `test-changed`（Stop/SubagentStop で `scripts/test-changed-crates.sh` →
  `cargo test -p <crate>`、`:178`）。**`test-changed` の費用は transcript に出ず未測定**（[F]: 最大の未観測コスト候補）。
- 冗長性の原因（[F]）: (1) 手書き target 一覧が積み上がる編集-再実行 (2) 回帰ファイルが増え再列挙される（`condukt-worker.md:71`、規則 4 の
  「変更 crate のテスト」）(3) donegate `test-changed` が targeted 実行後も crate 全体を回す (4) verifier が空 ledger の新 worktree で再実行
  (5) ledger key が**コマンド文字列そのもの**（flag 順・`--quiet`・`| tail` で key が変わる）(6) `testscope.rs:149-157` に列挙された穴
  （`--manifest-path`、`git -C`、source したスクリプト、`--cmd` 無し tdd）。
- 在庫（[F]）: test `.rs` 1,655 ファイル、`#[test]` 16,067（`tests/` 内 11,110）、blastguard は 5,751 テスト / 649 top-level test file =
  **649 リンクバイナリ**、14 日で +318 ファイル（blastguard 244）、修正ごとに `*_YYYYMMDD.rs` が 1 本増える。

### 設計（ユーザー裁定 2026-12-06 を中核に据える）

**裁定: 「テストの call graph（テスト本体＋それが到達する全コード）が変わっていないなら、そのテストを実行するのは不適切。
テスト実行時間は現在の開発で最大の負担」。** S2 の中核は **call-graph ベースの test 選択**。file/crate 単位の選択は
「graph が決まらないときの fallback」で、発動は log に記録し測定する（無言発動禁止）。

**選択規則**: テスト T の到達集合から `reach_hash(T)` を作り、**T は `reach_hash(T)` が「T が最後に pass した時の hash」と異なるときだけ
実行する**。key = (T の識別子, reach_hash)。判定単位は個々の test fn。testscope は「コマンドが走らせるテストの全てが同一 hash で pass 済み」の
とき deny し、理由と前回 pass の記録を逐語表示する（一部だけ冗長なら allow し、冗長分を log に記録）。コマンドが走らせるテストの列挙は
対象ファイルの静的走査で行い、走査不能なら判定不能 = allow（実行）。

**graph**: 既存の字句ベース `crates/harness-core/src/callgraph.rs`（D-Q11）を使う。関数の戻り値は `build_graph`→`Vec<Edge>`、
`callers_of`/`callees_of`→参照 Vec のみで、**`Determination` を返すのは `load_graph`（:417）だけ**。`Edge` は name ベースで
ファイル・本文 span を持たないため、T3 で「name → 定義ファイル」の写像を追加する。graph は **repo 全体**（全 crate の `src/`・`tests/`・
`build.rs`）を 1 つの graph として扱う（crate 単位に切らない。I）。

**hash 対象の範囲（B。保守側を採用）**: 到達経路上の**各ファイルの全内容**（item 単位ではなくファイル単位）。したがって item の上の attribute・
doc comment（`#[derive]`/`#[cfg]`/`#[should_panic]`/`#[serde]`）、`use`（alias・glob 含む）、`mod` 宣言、同ファイルの top-level item の変更は
すべて hash を変える。テスト本体のファイルと、`mod common;` 等で取り込まれる補助ファイルも含む。

**subprocess reach（A）**: テストファイルが `CARGO_BIN_EXE_<bin>`・`cargo_bin("<bin>")` を参照するとき、その bin の entry
（`src/main.rs` または `src/bin/<bin>.rs` の `fn main`）への edge を張り、**そこからの到達集合を丸ごと** T の reach に加える。bin 名は当該 crate の
`Cargo.toml`（`[[bin]]`/package 名）で解決する。**解決できない subprocess（動的な文字列・環境変数由来・`Command::new(<パス>)`）は判定不能 = 常に実行**。
（測定条件: rev 9e11d5850、2026-12-06。`git grep -lE 'CARGO_BIN_EXE|cargo_bin' -- 'crates/*.rs'` = 1211（全 crates/*.rs が対象）、`git grep -l '#[test]' -- 'crates/*/tests/*.rs'` = 1618。**母集団の範囲が違う**ため比率としては使えず、[F] の 1,655 とも別測定。T3 の task が同一範囲で測り直す。）

**hash 入力（C・E）**: 判定時に**作業ツリーの現在のバイト**を読む（untracked ファイルを含む。`git ls-files -co --exclude-standard` の列挙＋読み取り。
index・tree id・キャッシュ済み hash は使わない）。列挙/読み取りに失敗したら判定不能 = 実行。追加入力: `Cargo.lock`、到達経路上の crate の
`Cargo.toml`・`build.rs`、`rust-toolchain(.toml)`、`.cargo/config*`、当該コマンドの feature 集合・profile・target、`include_str!`/`include_bytes!`
の参照先と fixture。

**判定不能述語（D）**: `reach_determinable(test) -> Determinable | Undeterminable(reason)` を純関数として実装し、1 規則 1 fixture で固定する。
次のいずれかが到達ファイルにあれば `Undeterminable`（= 常に実行）:
1. 既知の安全な std マクロ（`assert*`/`debug_assert*`/`format`/`print*`/`eprint*`/`write*`/`vec`/`panic`/`unreachable`/`todo`/`unimplemented`/
   `matches`/`dbg`/`concat`/`stringify`/`line`/`file`/`column`/`cfg`）以外のマクロ呼び出し、`macro_rules!` 定義・crate 内マクロの使用。
2. 既知リスト（`#[test]`/`#[should_panic]`/`#[ignore]`/`#[cfg]`/std の derive：Debug/Clone/Copy/PartialEq/Eq/Hash/PartialOrd/Ord/Default）以外の
   derive・proc-macro・attribute マクロ（例: serde の derive、`#[tokio::test]`）。リストの拡張は RED を伴う変更でのみ行う。
3. `include!`（`_str`/`_bytes` 以外）、`#[path]`、解決できない `mod`、`build.rs` が `OUT_DIR` に生成するコードの取り込み、FFI/`extern`、動的ロード。
4. 名前で定義に解決できない呼び出し（定義が repo 内に見つからず Cargo.lock 管理外とも言えない）。
5. 実行時に読む env/設定/外部ファイル（`std::env::var`、`File::open`、`read_to_string` 等）。**宣言方法が決まるまで（Q12）は常に判定不能**。
6. **plain path でない impl 対象**: blanket impl（`impl<T: Bound> Trait for T`）、`for &Type`・`for Vec<Type>`・`for Box<dyn ..>` 等、対象が plain path でない `impl` が到達ファイルにあれば `Undeterminable`（常に実行）。
**sound な over-approximation として扱うもの**（判定不能にはしない）: 同名 symbol・trait method・generic は**同名の全定義の和集合**を到達に含める。
暗黙の trait 呼び出し（`==`・`{:?}`・hash・順序・index・`Fn`・`Drop`・`Deref`・演算子・`?` 等）は trait 名を列挙せず、
**規則「到達した Type について、repo 内の `impl <Trait> for <Type>` ブロックはすべて reach に含める」**で扱う（trait の種類を問わない）。
本書は過小近似を許容しない（D-Q11）。上記の述語に漏れがある場合は RED を足し、漏れが塞がるまで該当形は述語に追加して実行側へ倒す。

**pass の帰属（F）**: libtest 出力の `test <name> ... ok` 行として**観測された test だけ**を pass とする。`running 0 tests`・`ignored`・出力が
parse できない実行・終了コード非0 は pass を記録しない（0-tests-run defect、rulings-20261127-batch）。

**donegate**: `test-changed` を reach_hash 選択に置換（T4）。T1 は reach 導入前の暫定（crate/target 単位）で、fallback として T4 後も残る。
**A 完了フェーズへの後ろ倒し**（D-Q3）: aggregate テストは `crates/<c>/testplan.toml` の `aggregate = [...]` で宣言し、`--test` 指定とファイル配置は
変えない（`[[test]]` 集約は行わない）。phase=completion でのみ許可、phase 判定不能なら後ろ倒ししない。

### phase（実装順 = 番号順。**T1 が最優先**）

**S2-T1 `donegate-testchanged-fix`（最初に直す。reach 導入前の暫定）**
- touched_files: `donegate.toml`（:63-67 の `[[check]] name = "test-changed"`）、`scripts/test-changed-crates.sh`（:178 の whole-crate `cargo test -p`）、
  `scripts/tests/test_test_changed_crates.py`（新規）。donegate の Rust 側は触らない。
- done_criteria: (1) crate ごとに (crate, 所要時間, 実行テスト数, key, 結果) を測定 log に記録（[F]: transcript に出ず費用未測定）。
  (2) **key** = 作業ツリー全体のバイトの hash（`git ls-files -co --exclude-standard` の列挙、untracked 含む。index・tree id は使わない）＋ `Cargo.lock`
  ＋ toolchain（`rust-toolchain(.toml)`）＋ `.cargo/config*` ＋ feature 集合。crate 単位ではなく**ツリー全体**で取るので、src/ だけの変更も、
  harness-core だけの変更も、他 crate の target の key を変える（過小近似にならない粗い側）。
  (3) **target（lib・bins・`tests/<name>.rs`）が pass 済みと数える条件**: その target の**フィルタ無し実行**が、無視されていない全テストを実行し、
  その全てが `test ... ok` を出したときだけ（libtest 出力で観測。`running 0 tests`・非0終了は不可）。**名前フィルタ付きの部分実行は target を記録しない**。
  同一 key で pass 済みの target は再実行しない。(4) **未記録の target・key 不一致・ledger 読込不能・target 列挙不能は従来どおり実行**（列挙不能は crate 全体）。
- RED: ①pass 済み・無変更の target のみの Stop → 実行 0 ②crate 内に**未記録の target があれば、他が記録済みでも Stop で実行される**（G）
  ③**src/ だけを変更 → `tests/x.rs` target が実行される**（key がツリー全体のため）④**harness-core だけを変更 → 以前 pass 済みの依存 plugin の
  target が実行される** ⑤**フィルタ付き部分実行の ok は target を記録しない**（次の Stop で実行される）⑥untracked 新規テストファイル → 実行
  ⑦ledger 破損 → 実行 ⑧失敗は block のまま ⑨`running 0 tests` は記録されない ⑩toolchain / `.cargo/config` / feature 集合の変更 → 実行
  ⑪**T3 の述語 5 を T1 にも適用**: env・gitignore 対象ファイル・working tree 外ファイルを読む target（字句検出: `std::env`・`env!`・ignore 対象パスへの `include_*`・絶対パス）は、同一 key で pass 済みでも skip せず常に実行する。テスト源を走査できない場合も実行。
- fail-closed: スキップは「同内容で pass を観測できた」ときだけ。

**S2-T2 `testlog`**（testscope 側の測定 log）
- touched_files: `crates/condukt/src/testscope.rs`、`crates/condukt/src/testscope/rerun.rs`、`crates/condukt/tests/testscope_testlog.rs`、condukt の version 3 ファイル lockstep
- done_criteria: `testscope-confirm` が `(command 正規形, 内容 hash, duration, test 単位の結果, task id, selection=reach|fallback|full, 理由)` を
  `~/.condukt/testlog/<run>.jsonl` に追記（T1 と同形式）。書込失敗は表面化し、deny/allow は log に依存しない。
- RED: ①1 回の実行で 1 行 ②log 先が書けないとき deny/allow 不変・failure 件数増 ③失敗テストは result=fail ④`running 0 tests` は pass にならない。

**S2-T3 `callgraph-selection`（中核。依存 T2）**
- touched_files: `crates/harness-core/src/callgraph.rs`（name→定義ファイル写像、reach、`reach_determinable`、reach_hash）、
  `crates/condukt/src/testscope/packages.rs`、`crates/condukt/src/testscope.rs`、`crates/harness-core/tests/callgraph_reach.rs`、
  `crates/condukt/tests/testscope_reach.rs`、harness-core は Cargo.toml micro bump、condukt は 3 ファイル lockstep
- done_criteria: 上記の選択規則・hash 範囲・hash 入力・判定不能述語・pass 帰属をすべて実装。fallback（graph `Undetermined`、列挙不能）は
  file/crate 単位に落とし、理由つきで log。
- RED（各 fixture で「実行側に倒る」ことを assert）: ①到達集合外の関数の変更 → hash 不変 → deny ②到達集合内の関数 1 つの変更 → 実行
  ③到達ファイルの `use` 行（alias・glob）だけの変更 → hash 変化 ④item 上の attribute（`#[cfg]`/`#[should_panic]`/`#[derive]`）だけの変更 → hash 変化
  ⑤`include_str!` 先 fixture の変更 → hash 変化 ⑥**untracked の新規ファイルが到達経路に入る**変更 → hash 変化（C）
  ⑦`CARGO_BIN_EXE_x` を使うテスト: x の `main` から到達する関数の変更で実行（A）⑧bin 名が解決できない subprocess → 常に実行（A）
  ⑨`Cargo.lock`・`rust-toolchain.toml`・`.cargo/config.toml`・feature 集合の変更 → hash 変化（E）⑩**harness-core の関数を変更 → それを呼ぶ別 crate の
  テストが選択される**（I）⑪述語 1〜6 の各形（未知マクロ、非 std derive、`include!`、解決不能 mod、`env::var`）→ `Undeterminable` → 実行
  ⑫`test ... ok` が観測されない実行・`running 0 tests`・前回 fail → pass 扱いにならない（F）⑬graph load 失敗 → 実行（fallback、log に記録）⑭**手書きの `impl PartialEq for X` だけを変更し、テストは `assert_eq!` しか使っていない → テストが実行される**（暗黙の trait 呼び出し規則）⑮**blanket impl（`impl<T: Bound> Trait for T`）だけを変更 → テストが実行される**。`for &Type`・`for Vec<Type>`・`for Box<dyn ..>` 等の非 plain path 対象も同様に判定不能 → 実行。
- fail-closed: 判定不能・未立証 = 実行。「到達しないはず」は予測なので UNVERIFIED として実行する。

**S2-T4 `donegate-reach`（依存 T3）**
- touched_files: `donegate.toml`、`scripts/test-changed-crates.sh`、`scripts/tests/test_test_changed_crates.py`
- done_criteria: `test-changed` が T3 の選択を使い、**crate をまたいで**到達するテストを実行する。`test-changed-crates.sh:13-16` の
  「依存 crate の fan-out は CI の仕事」という KNOWN LIMITATION を撤去する（CI 依存は §7 違反）。T3 が判定不能のテストは**常に実行**する（T1 の暫定へ落として skip することはしない。D-Q11・T3 と同じ）。T1 の暫定は T3 が graph を作れない場合の crate/target 単位 fallback としてのみ残り、その発動は log に記録する。
- RED: ①harness-core の関数変更 → 依存 plugin の当該テストが Stop で実行される ②到達しない plugin のテストは実行されない ③T3 が判定不能のテスト → 常に実行（T1 の ledger に pass があっても skip しない）④選択器そのものの失敗 → fallback（実行）で log に記録。

**S2-T5 `ledger-key-normalize`**（依存なし）
- touched_files: `crates/condukt/src/testscope/rerun.rs`、`crates/condukt/tests/testscope_keynorm.rs`
- done_criteria: flag 順違い・`--quiet`・`| tail -n 5` 付与が同一 key。`--test` 集合が違えば別 key。
- RED: ①flag 順違いが同一 tree で deny ②`| tail` 付与で deny ③target が 1 つでも違えば deny しない ④パース不能は key を作らない（他規則は従来どおり）。

**S2-T6 `testscope-holes`**
- touched_files: `crates/condukt/src/testscope.rs`、`crates/condukt/tests/testscope_holes.rs`
- done_criteria: `testscope.rs:149-157` 列挙の穴のうち静的に判定できるもの（`--manifest-path`、`git -C`、`--cmd` 無し tdd）を既存規則の対象にする。
  静的に解けない形（source したスクリプト）は deny/ask に倒し理由を逐語表示。
- RED: 各形が素の full-suite と同じ verdict／静的に解けない形は Allow にならない。

**S2-T7 `completion-deferral`（依存 T3）**（D-Q3）
- touched_files: `crates/condukt/src/testscope.rs`、`crates/condukt/src/state.rs`（無ければ phase を持つ該当ファイルに読替）、`crates/donegate/src/`、
  `crates/condukt/src/testplan.rs`（新規）、`crates/condukt/tests/testscope_deferral.rs`
- done_criteria: `crates/<c>/testplan.toml` の `aggregate = [...]` に載る target は phase=completion 以外で deny。completion で 1 回だけ許可、以降は
  ledger で deny。完了ゲートは宣言された aggregate 集合の green（`ok` 観測・内容 hash 付き）を要求。`testplan.toml` が parse 不能・phase 判定不能 →
  後ろ倒しせず通常規則（実行側）。
- RED: ①implementation phase で aggregate → deny ②completion で初回 allow・2 回目 deny ③phase 判定不能 → 後ろ倒ししない ④aggregate 未実行のまま
  Stop → block ⑤`testplan.toml` 破損 → block せず実行側、ただし破損を表示 ⑥`--test` 指定とファイル配置が変わらない。

**S2-T8 `skip-audit-sample`（依存 T2, T3）**（H）
- touched_files: `crates/condukt/src/testscope.rs`（`condukt testscope audit` サブコマンド）、`crates/condukt/tests/testscope_audit.rs`
- done_criteria: reach_hash 一致で skip された test を、割合（**Q2 で未決。暫定値は置かず、Q2 の裁定までこの phase はブロック**。抽出は (test id, 日付) の hash による決定論的抽出）で実際に再実行し、結果を T2 の log に
  `audit=true` で記録。再実行で fail したら「skip したが fail」件数を表面化し、当該判定規則を疑う finding を起票する。実行は `daily` の登録タスク（local）。
- RED: ①抽出が決定論的 ②skip 済みでも fail する fixture → 件数 1 と finding ③割合設定が不正 → 実行（抽出 0 にしない）。
- fail-closed: audit が一度も走っていない期間、KPI「skip したが後で fail」は **`unmeasured`**（0 にしない）。

**S2 KPI（T1/T2 の log から。導入前後を同じ式で比較）**: **変更あたりのテスト壁時間**、**変更あたりの実行テスト数**、同一 target の再実行回数
（[F] 基準: 約 14.6 回/target）、donegate `test-changed` の費用（初めて測る）、selection=fallback の割合（無言発動 0）、
「skip したが audit 再実行で fail」件数（T8 が無い期間は `unmeasured`。目標 0）。**基準値は [F]、改善目標値は測定後に人間が決める**（Q5）。

---

## S3. AI Optimizer（自己改善ループ）

### 位置づけ

evalkit / curate / replaykit / tracekit / trajectoryeval は削除せず AI Optimizer の評価基盤として統合する
（ruling-20261206-ai-optimizer。現状は未配線のため使用実績ゼロ、[F]）。`docs/DESIGN-ai-optimizer.md` の位置づけは本書 S3 に吸収する
（別文書を作るかは未決 Q6）。

### 先行研究からの設計制約（[R]、abstract/公式ページ確認分のみ）

- evaluator は自分で編集できない場所に置く・自己申告は証拠でない（SICA、DGM の reward hacking）。反省は増分 delta のみで全面書き換えをしない
  （ACE: brevity bias / context collapse）。機械 evaluator が在る所だけ自動進化（AlphaEvolve）。
- 最適化には metric と dev set が要る（DSPy/MIPROv2、TextGrad、OPRO）。単一 metric への過適合は Pareto 的に避ける（GEPA）。
- ルールの追加には常にコスト（Chroma Context Rot）。**未確認**: SICA の overseer の詳細、ExpeL の vote 加重（[R] 明記）。

### ループ（[R] の提案を task 化）

1. 観測（append-only ledger。改善対象のコードから書き込み不能）
2. 失敗/無駄 pattern の**決定論的**採掘（LLM は名付け・要約だけ。数えるのは機械）
3. 変更提案。優先順位: **型/コンパイルエラー > hook/gate > test > skill > prose**（優先順位の a=型/コンパイルエラー、b=hook/gate、c=test、d=skill。prose は a〜d のどれでも解決できない理由を要する）
4. 独立 RED（別 Agent・別モデル、F→P オラクル）
5. worktree で実装（sonnet）、opus が verify
6. held-out replay で評価（時間分割 corpus、FP/FN、kill-rate）。evaluator と corpus は hook で書込み保護
7. 緩和系は人間批准。厳格化は verify 後に batch auto-merge 候補（線引きは D-Q4。`undetermined` は批准へ）
8. merge 後に効果追跡。**改善が無ければ revert 候補**

### データ源（パスは 2026-12-06 にこの環境で `ls` して存在を確認したもの。件数は [F] の測定で、継承せず task で測り直す）

| 源 | パス | 備考 |
| --- | --- | --- |
| blastguard block log | `~/.blastguard/blocks/blocks.jsonl`（存在確認済み） | [F]: 19.5MB。同 dir 親に `learned/`・`approvals/`（Ask learning: 17 allow / 1 deny promotion、new_promotions 0 [F]） |
| done backlog | `<repo>/.backlog/tasks.done.toml`（存在確認済み） | [F]: 2,406 件の done が未採掘 |
| transcripts | `~/.claude/projects/<slug>/*.jsonl`（`~/.claude/projects/-Users-yuki-src-harness` の存在確認済み） | session 単位 |
| tdd proofs | `~/.tdd/state`（存在確認済み） | [F]: gate 用のみで読み戻し無し |
| difflog | `~/.difflog`（存在確認済み） | [F]: 「difflog 1,435」と読み戻し無しの記載のみ。件数の単位は [F] 原文に無い |
| session-insights record | `<obsidian_vault>/<record_dir>/`（**設定値**。`crates/session-insights/README.md`。この環境では `ls` で解決できず未確認） | 解決不能なら `Undetermined`（空扱いにしない） |

**record-audit は 2026-11-19 以降 stale**（[F]）。O1 は上の各パスを reader の入力にし、**存在しない・読めない源は `Undetermined`**
（`ls` で確認できたのは上表の「存在確認済み」だけ。他は task 内で確認する）。

### phase

**S3-O1 `observation-ledger`**
- touched_files: `crates/harness-core/src/optimizer/ledger.rs`（新規）、`crates/harness-core/src/lib.rs`、`crates/harness-core/tests/optimizer_ledger.rs`、
  `crates/harness-core/Cargo.toml`
- done_criteria: 読み取り専用 reader（各データ源を共通 `Observation` に正規化）。ledger 本体は append-only で、書き込み側 API は
  観測 hook 専用モジュールに限定。読めない源は `Undetermined` として結果に残す（空集合で返さない）。
- RED: ①壊れた行を含む源で `Undetermined{reason}` が返り件数が表示される ②空の源（読めて 0 件）と読めない源が別の値
  ③reader が書き込み API を持たない（コンパイル時に不可能であることを trybuild 相当で assert）。
- fail-closed: 採掘結果の「該当無し」は全源が `Known` のときだけ。1 源でも `Undetermined` なら結論は `Undetermined`。

**S3-O2 `write-protect-evaluator`**（**ブロッカー: Q7 置き場**）
- touched_files: `crates/blastguard/` もしくは専用 gate crate の rules table（データ行）、`scripts/protected-evaluator-paths.json`（新規）、
  対応する tests。**blastguard の範囲は command safety のみ（blastguard-scope-only-command-safety）なので、置き場所は未決 Q7**
- done_criteria: protected パス（evalkit/replaykit/curate/tracekit/trajectoryeval の corpus と evaluator、ledger、本ゲート自身）への
  Edit/Write/Bash 書き込みを **optimizer の worktree session から**拒否。拒否は理由と path を逐語記録。
- RED: ①protected path への Write が deny ②迂回形（`cp`、`sed -i`、リダイレクト）も同 verdict ③optimizer でない通常 session は
  影響を受けない（FP にならない）④判定不能（パス解決失敗）は deny。
- fail-closed: パスを静的に解けなければ deny。

**S3-O3 `pattern-miners`**（依存 O1）
- touched_files: `crates/harness-core/src/optimizer/mine.rs`、`crates/harness-core/tests/optimizer_mine.rs`
- done_criteria: `blocks.jsonl` の繰り返し shape（同一 shape が ≥2 session で出現）、done backlog の同種修正、transcript の同一是正
  を決定論的に集計し `Candidate{pattern_id, evidence[], sessions, kind_hint}` を出力。
- RED: ①同 shape 2 session で候補になる ②1 session だけでは候補にならない ③集計が LLM に依存しない（同一入力で同一出力）
  ④evidence は元行への逐語参照（要約だけの候補は無効）。
- fail-closed: evidence を辿れない候補は採用しない。

**S3-O4 `heldout-replay`**（依存 O1、O2。ブロッカー: Q7）
- touched_files: `crates/evalkit/`、`crates/replaykit/`、`crates/curate/`、`crates/tracekit/`、`crates/trajectoryeval/`（各 version 3 ファイル
  lockstep）、`crates/evalkit/tests/heldout_split.rs`
- done_criteria: corpus を**時間分割**（古い=dev / 新しい=held-out）し、候補変更を held-out で再生して FP/FN を出す。split 境界は
  corpus ファイルに固定し、候補の生成側からは読めない。5 plugin の配線（replaykit→evalkit golden→trajectoryeval）を 1 本のコマンドにする。
- RED: ①held-out にだけ存在する事例を dev 側の改変で当てられない（split 漏れ検出）②FP/FN が既知の合成 corpus で期待値と一致
  ③replay 実行自体が失敗 → 「FP/FN 0」ではなく `Undetermined`。
- fail-closed: replay 不能は不合格。generator≠scorer: 採点は別モデル/別プロセス。

**S3-O5 `proposal-pipeline`**（依存 O3, O4）
- touched_files: `crates/condukt/src/`（optimizer 入口。提案を task spec に落とす）、`crates/condukt/tests/optimizer_proposal.rs`
- done_criteria: Candidate → 変更種別を優先順位（型 > hook/gate > test > skill > prose）で選び、task spec（touched_files・done_criteria・
  reproduction_tests）を生成。prose を選ぶ場合は「型/gate/test/skill で解けない理由」を必須とし、無ければ spec を拒否。
  RED テストは**実装 worker と別 Agent/別モデルに割当**（割当記録を残す）。
- RED: ①prose 提案に理由が無ければ拒否 ②RED 作成者 = 実装者の組み合わせは拒否 ③hook/gate 化できる候補を prose にしようとすると
  優先順位違反で拒否。
- fail-closed: 種別判定不能は上位（人間）へ ask。

**S3-O6 `ratification-classifier`**（依存 O5）
- touched_files: `crates/harness-core/src/optimizer/ratify.rs`、`crates/harness-core/tests/optimizer_ratify.rs`
- done_criteria: diff を `tightening` / `loosening` / `neutral` / `undetermined` に分類。loosening・undetermined・evaluator/corpus 変更・prose
  変更は**人間批准待ち**。`tightening` のみ auto-merge 候補（D-Q4: tightening・RED 付き bug 修正・必要テストを落とさない実行削減のみ。それ以外と undetermined は批准）。
- RED: ①ゲートの deny 行削除・閾値緩和・allow 行追加 → loosening ②テスト削除・`#[ignore]` 追加 → loosening ③判別不能な diff → undetermined
  （auto-merge に載らない）④evaluator パスの変更は常に批准待ち。
  ⑤prose・CLAUDE.md・memory の diff → 常に人間確認（auto-merge に載らない）⑥テスト実行削減の diff は、S2 の RED（必要テストを落とさない証明）が添付されていなければ undetermined ⑦bug 修正は F→P オラクルの RED が添付されていなければ auto-merge に載らない。
- fail-closed: 分類器の panic/不能は undetermined。**ゲート緩和件数の目標は 0**（KPI）。

**S3-O7 `effect-tracking-revert`**（依存 O5。ブロッカー: Q2 の window 長）
- touched_files: `crates/harness-core/src/optimizer/effect.rs`、`crates/harness-core/tests/optimizer_effect.rs`
- done_criteria: merge した変更ごとに「狙った pattern の再発率」を事前/事後の同一長 window で比較。**改善なし**または**測定不能**なら
  revert 候補として起票（自動 revert はしない。revert の merge も worktree 経由）。window 長は未決 Q2 と同系の設定値。
- RED: ①再発が減っていない → revert 候補 ②データ不足 → `unmeasured`（改善とは読まない）③改善あり → 候補にならない。
- fail-closed: 効果が観測できない変更を「効いた」と記録しない。

**S3 KPI**: 同一是正の再発率（主）、replay の FP/FN、常駐 context、promotion 数、revert 数、ゲート緩和件数（0 維持）。
**多目的**で見る（単一 metric への過適合防止。[R] GEPA）。

---

## S4. prose → mechanism 化と肥大防止（CLAUDE.md / memory）

### 現状（[F]）

CLAUDE.md は 334 行 / 30KB（公式の目安は ~200 行 [R]）。MEMORY.md 88 行 / 14KB、memory 89 ファイル / 245KB。標本 15 件のうち
コードで強制済み 5 / 部分的・prose のみ 5 / 失効（handoff・session 限定）5。memory に status/supersedes は無く、memory→強制コードの
リンクも無い。CLAUDE.md の機械検査は `GATE_CRATES`（`check-gate-crates-sync.py`）だけで、`check-file-growth` は CLAUDE.md/memory を
対象にしない。memory を検査するものは無い。

### 方針

- **昇格規則**: 同じ是正が ≥2 の独立 session で再発し、かつ**検査可能な述語として書ける**なら hook/gate 候補。CLAUDE.md には 1 行の
  ポインタだけ残す。述語にできないものは prose のまま `untestable` と印を付け、人間に ask（[R]）。
- **肥大防止**: item 単位の delta のみ（ファイル全面書き換えは reject。[R] ACE）。item ごとに使用証拠（参照、起こした block/是正、最終参照日）を持つ。
  「未使用かつ未違反が N 日」で archive（git で復元可能・**元の逐語 evidence を残す**）。N の初期値は [R] の 60 日だが**観測値ではない**（未決 Q2）。
  増加は同量の archival と対にする。上限は ratchet（D-Q9。現状サイズが上限、増加は block、規則が hook へ移るたび上限を下げる）。[R] の目安は CLAUDE.md ~200 行、MEMORY.md 先頭 200 行 / 25KB のみが読み込まれる点で、初期上限ではない。

### memory frontmatter（機械可読。追加キー）

```yaml
status: active | superseded | archived | handoff
supersedes: [<file>]          # 任意
enforced_by: [<path or hook>] # 任意。強制コードへのリンク。存在しないパスはエラー
expires: YYYY-MM-DD           # status=handoff では必須
```

### phase

**S4-M1 `memory-frontmatter-check`**
- touched_files: `scripts/check-memory-frontmatter.py`（新規）、`scripts/tests/test_check_memory_frontmatter.py`、`.githooks/pre-commit`
- done_criteria: memory ディレクトリ `~/.claude/projects/<slug>/memory/`（repo 外）の全 memory を検査。**`<slug>` は cwd から作らず、git の common dir
  （`git rev-parse --git-common-dir`）から求めた main working tree のパスで導出する**（commit は linked worktree で行われるため。worktree の cwd から導出すると
  存在しない slug になり、検査が常に not applicable に倒れる）。common dir を解決できない → block。status 無し・未知値・`enforced_by` が実在しない・
  `supersedes` が実在しない・handoff に `expires` 無しはエラー。pre-commit に配線。
  **main の slug の dir が存在しない（他 clone・CI 無しの環境）→ 「not applicable: memory dir 不在」を明示メッセージで出し exit 0**（これが唯一の not applicable）。
  **存在するが読めない（権限・IO 失敗）→ block**。
- RED: 各違反 1 件ずつで非0／正常は 0／**linked worktree から実行しても main repo の slug を解決する**／**main の slug の下に dir が無い場合だけ**
  exit 0 かつ `not applicable` を stdout に出す（worktree の cwd 由来 slug が無いことを理由にした not applicable は不可。沈黙しない）／
  common dir 解決失敗 → 非0／dir が存在して chmod 000 → 非0／パース不能ファイル → 違反として列挙。
- fail-closed: 「存在しない」と「読めない」を区別し、後者は block。

**S4-M2 `prose-budget-ratchet`**（D-Q9）
- touched_files: `scripts/check-prose-budget.py`（新規）、`scripts/prose-budget.baseline`、`scripts/tests/test_check_prose_budget.py`、`.githooks/pre-commit`
- done_criteria: CLAUDE.md 行数/バイト、MEMORY.md 行数/バイト、memory ファイル数を測り、**現状（commit 時点の baseline）を上限**とする ratchet。
  増加は pre-commit で block。減少時は baseline を下げる更新だけを許可し、**baseline を上げる commit は loosening として block**
  （批准は S3-O6 と同規則）。規則が hook に移った分だけ上限を下げる運用（上限の目標値 ≤200 行 / 25KB は [R] の公式目安であって上限の初期値ではない）。
- RED: ①baseline 超過 → block ②baseline 以下 → pass ③baseline 欠落・parse 不能 → block ④baseline を引き上げる commit → block
  ⑤measurement 対象ファイルが無い（CLAUDE.md 欠落）→ block。
- fail-closed: 測定不能は block。

**S4-M3 `item-delta-check`**（「item 単位の delta のみ」の機械化。[R] ACE）
- touched_files: `scripts/check-prose-delta.py`（新規）、`scripts/prose-delta.toml`、`scripts/tests/test_check_prose_delta.py`、`.githooks/pre-commit`
- done_criteria: CLAUDE.md / MEMORY.md / memory ファイルへの staged diff を item（見出し・箇条書き 1 項目）単位に分解し、
  **全面書き換え**（変更行/全行の比が `prose-delta.toml` の比率以上、または見出し構造の過半が同時に変わる）を reject。比率は Q2 と同じ扱いで
  task 時に測って決める（本書は数値を置かない）。diff の分解に失敗したら reject。
- RED: ①1 項目だけの追加・修正は pass ②ファイル全体を書き換える diff は reject ③項目の再整列のみでも reject（item 内容が同一かを
  判定できなければ reject）④diff 取得失敗 → block ⑤新規ファイルの追加（memory 1 件）は pass。
- fail-closed: 判定不能 = reject。

**S4-M4 `memory-backfill`**（依存 M1。**ブロッカー Q8**）
- touched_files: memory 全ファイルの frontmatter（repo 外）。実行主体・批准手順は Q8
- done_criteria: **task 実行時に件数を数えて**（本書は件数を継承しない）全 memory へ `status` を付与。失効（handoff 等）は `archived`、
  強制コードがあれば `enforced_by` を記入。判断が要るものは一覧にして人間に返す（Agent は自己判断で archive しない）。
- RED: M1 のチェッカが全 memory で 0 終了。archive 項目の逐語 evidence が archive 先に存在（内容欠落なし）。
  backfill 前後の memory ファイル数が一致（削除していない）。

**S4-M5 `usage-evidence-archival`**（依存 S1-U4、S3-O1。ブロッカー Q2 の N）
- touched_files: `scripts/memory-usage-evidence.py`（新規）、`scripts/tests/test_memory_usage_evidence.py`
- done_criteria: item ごとの最終参照日・起こした block/是正件数を出し、未使用かつ未違反が N 日超の item を archive **候補**として出力
  （自動 archive はしない。prose 変更なので人間確認＝D-Q4）。測定日が N に満たない期間は `unmeasured`。
- RED: ①参照のある item は候補にならない ②測定日不足 → `unmeasured` ③候補に元の逐語本文と evidence が付く。
- fail-closed: telemetry 欠落期間を「未使用」と読まない。

**S4-M6 `promotion-detector`**（依存 S3-O3）
- touched_files: `scripts/promotion-candidates.py`（新規）、`scripts/tests/test_promotion_candidates.py`
- done_criteria: 同一是正が ≥2 session で再発し述語化の入力（block 理由・再現コマンド）が揃うものを hook/gate 昇格候補として出力。
  述語にできないと判定したものは `untestable` で ask 一覧へ。
- RED: ①2 session で候補 ②1 session では候補にならない ③述語化入力が欠ける → `untestable`（黙って捨てない）。

**S4-M7 `handoff-expiry`**（依存 M1）
- touched_files: `scripts/check-memory-frontmatter.py`、`scripts/tests/test_check_memory_frontmatter.py`
- done_criteria: `status: handoff` かつ `expires` 超過は pre-commit でエラー（archive か延長理由の記録を要求）。memory dir 不在は M1 と同じ not applicable。
- RED: expires 過去 → 非0、未来 → 0、expires 欠落 → 非0。

**S4 KPI**: CLAUDE.md / MEMORY.md の行数・バイト（ratchet の上限推移）、memory の active 比率、昇格数、archival 数と revival 数、ゲート緩和件数（0）。

---

## S5. fugu-router 測定（ポインタのみ。本書では仕様化しない）

fugu-router の統計が「測っていると称するもの」を測っていない問題（[M]、2026-12-06 監査）は別 run
**run-20261206-015116-85015（実行中）**で修正している。要点は [M] の goal: banner が verifier 判定と merge churn の pass を混ぜている、
cost が scored episode の 9.3% にしか載らない、harvest が timeout する、`store::load` が壊れ行を黙って捨てる、tier 畳み込みが不足、
タスク規模・試行回数が未記録。**S0 の人手介入率・コスト KPI（S0-1）の入力としてはこの修正が済むまで使えない**（Q10）。

---

## 裁定済み事項（ユーザー裁定 2026-12-06。以後の phase に符号化済み）

- **D-Q11 call graph**: 字句ベースの `callgraph.rs` を使う（parser 型 graph は導入しない）。**到達が判定不能なテストは常に実行**する。
  過小近似を「許容」する裁定ではない。述語は S2「判定不能述語」で明示し RED で固定する。
- **D-Q3 aggregate テスト**: crate ごとに `crates/<c>/testplan.toml`（`aggregate = [...]`）で宣言する。`--test` 指定とファイル配置は
  変えない。`[[test]]` 集約は行わない。→ S2-T7。
- **D-Q4 auto-merge の線引き**: auto-merge してよいのは **ゲートの厳格化（tightening）／RED で裏付けた bug 修正／必要テストを落とさないと
  証明されたテスト実行削減**のみ。prose・CLAUDE.md・memory の変更は人間確認。ゲート緩和・閾値・evaluator は従来どおり批准必須。
  **`undetermined` は批准へ送る**（ai-optimizer ruling の human-ratified adoption と整合。auto-merge には載らない）。→ S0、S3-O6。
- **D-Q9 prose 予算**: **ratchet**。現状サイズを上限とし、増加は pre-commit で block。規則が hook へ移るたびに上限を下げる。→ S4-M2。

## 未決事項（本書では決めない。人間の裁定待ち）

- **Q1** usage report CLI の置き場（gauge の subcommand か、独立 plugin か）。ブロッカー: S1-U4、S1-U5。
- **Q2** 日数パラメータ: usage 保持日数、archival の N 日（[R] 初期 60 は観測値でない）、effect tracking の window 長、
  S2 の sampled re-run 割合。測定後に確定するか、先に仮置きするか。ブロッカー: S1-U5、S3-O7、S4-M5（仮置きなら着手可）。
- **Q5** S2 の改善目標値（[F] は基準のみ。目標は測定後）。
- **Q6** `docs/DESIGN-ai-optimizer.md` を別文書として残すか、本書 S3 に一本化するか。
- **Q7** S3-O2 の書込み保護の置き場（blastguard は command safety のみ。専用 gate crate を作るか、別 plugin に載せるか）。
  **ブロッカー: S3-O2（置き場確定まで着手不可）**。O2 に依存する O4 の「corpus 保護済み」前提も同様。
- **Q8** memory 本体は repo 外。frontmatter の検査・backfill の主体とパス（repo 内ミラーか、SessionStart 検査か）。
  **ブロッカー: S4-M4（backfill）**。S4-M1 は「dir 不在 = not applicable」で先行可（下記）。
- **Q10** fugu-router 統計は S5 の修正（run-20261206-015116-85015、実行中）待ちか、condukt run 記録から取り直すか。ブロッカー: S0-1 のコスト KPI。
- **Q12** reach_hash に混ぜる「実行時に読む env/設定」の宣言方法（テスト側の注釈か、静的検出か）。**ブロッカー: S2-T3 の
  「env/設定」項**（宣言が無い間は、`std::env::var`・`File::open`・`read_to_string` 等の参照を持つテストは判定不能 = 常に実行）。
