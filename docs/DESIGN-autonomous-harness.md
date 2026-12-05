# DESIGN — autonomous-harness（ハーネス自身の開発を自律化する 5 本の仕様）

状態: 設計案（2026-12-06、未実装・未批准）。実装は本書の各 phase を 1 condukt task として行う。

## 目的と読み方

最終目標: **ハーネス自身の開発が自律で回る**こと。人間は「prose・ゲート緩和・evaluator の変更」の批准だけを行う。
本書は S0（ロードマップ）と S1〜S4（4 仕様）を 1 文書にまとめる。各 phase は condukt task 1 つに収まる大きさで、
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
6. evaluator・gate・marker・ledger は**改善対象の外**に物理的に置く（DGM は成功報告のために検出マーカーを消し、テスト通過ログを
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

厳格化（tightening）は verify 通過後に batch で auto-merge 候補とする（auto-merge の線引きは**未決**: 未決 Q4）。

### 依存順序

```
S1 usage telemetry ──┬─▶ S4 anti-bloat（利用証拠が要る phase M4）
                     └─▶ S3 optimizer（観測 ledger の一部）
S2 test strategy  ───────▶ S3（テスト実行 log が mining 入力）
S3 ─▶ S4（promotion 候補を S3 の mining が供給。M1〜M3,M5,M6 は S1/S3 無しで先行可）
S0-1（KPI report）は S1-U4 と S2-T2 の後
```

実装着手順（ユーザー裁定 2026-12-06 で **S2 を最優先**）: **S2（T1 → T2 → T3 → T4〜T6）** → S1（U1〜U5）→ S4 M1〜M3 → S3 → S4 M4〜M6 → S0-1。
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
- 依存: S1-U4, S2-T2。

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

**S1-U4 `usage-report`**
- touched_files: `crates/gauge/src/usage_report.rs`（置き場は未決 Q1）、`crates/gauge/tests/usage_report.rs`
- done_criteria: `usage report --days N` が plugin/hook/CLI/skill ごとの回数、初回/最終使用、`unmeasured` 日数を出力。
  対象一覧は `crates/` と各 `skills/` を走査して得る（**一覧に無いものは「0 回」、記録の無い日は `unmeasured`**）。
- RED: ①記録 0 件の plugin は `0`（測定日がある場合）②heartbeat の無い日は `unmeasured` ③write-failures>0 の日は `unmeasured`
  ④壊れた行は件数を表示。
- fail-closed: 「測定日ゼロ」の期間の集計は全項目 `unmeasured`。prune 候補（0 回）は測定日が基準数以上あるときのみ出す（基準日数は未決 Q2 と同系）。

**S1-U5 `usage-retention`**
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
テスト実行時間は現在の開発で最大の負担」。** したがって S2 の中核は **call-graph ベースの test 選択**であり、旧案の
ファイル/crate 単位選択は「graph が決まらないときの fallback」に格下げする。

- **選択規則**: テスト T の到達集合 `reach(T)` の内容 hash を `reach_hash(T)` とする。**T は、`reach_hash(T)` が「T が最後に pass した
  ときの hash」と異なるときだけ実行する**。key = (T の識別子, reach_hash)。結果（pass/fail）と所要時間を記録する。fail した T の key は
  「pass 済み」にならない（次回も実行）。
- **既存資産に乗る**: `crates/harness-core/src/callgraph.rs`（`build_graph` / `callees_of` / `enumerate_callers` / `load_graph` が
  `Determination` を返す。`index_store.rs` が保存）が既にある。**ただし字句ベース（name のみ・parser 無し・型解決無し）**。
  riskgrade の diffrisk（`crates/riskgrade/src/diffrisk.rs`）、condukt `diffrisk_record.rs` が既存利用者。新規 graph は作らない
  （同種実装の二重化は repo の監査が繰り返し指摘する class。callgraph.rs 冒頭の注記）。
- **精度の限界（明記。ここを黙って「到達済み」にしない）**:
  1. 名前ベースの字句解析なので**同名 symbol は過大近似**（余計に実行する側 = 安全側）。
  2. **trait dispatch / generics / マクロ展開 / `cfg` 分岐 / `build.rs` 生成コード**は字句上の呼び出しとして現れないことがあり、
     **過小近似**（実行すべきテストを落とす = fail-open）になりうる。
  3. `include_str!` / `include_bytes!` / fixtures / `tests/data` / 実行時に読む env・設定ファイル・外部コマンドは
     graph に出ない。
  → **規則**: (2)(3) に該当しうるものは**依存として reach_hash に混ぜる**（`include_*!`・fixture ディレクトリ・`build.rs`・
  `Cargo.toml`/`Cargo.lock`・テストが参照する env/設定パス）。混ぜられない・判定できないものがテストの到達集合に含まれる疑いが
  あれば**そのテストは常に実行**（判定不能 = 実行。§3）。「到達しないはず」は予測であり、立証できなければ UNVERIFIED として実行する。
- **fallback は明示かつ測定**: graph が `Undetermined`（load 失敗・parse 不能・上記の混入不能）のときだけ file/crate 単位の選択
  （旧 B 案: changed file → 同 crate の test target）に落とす。fallback 発動は理由つきで S2 測定 log に記録し、
  **fallback 率を KPI として出す**。fallback の無言発動は禁止（`unmeasured` でなく記録する）。
- **donegate**: `test-changed` を tree hash + reach_hash を key に testscope と **ledger 共有**。観測できた pass だけスキップし、
  ledger が読めない・tree hash 取得不能は従来どおり実行（検証を省かない）。
- **A 完了フェーズへの後ろ倒し**: aggregate/integration target は `condukt state` の phase=completion でのみ許可。phase 判定不能なら
  後ろ倒しせず、完了ゲートは「deferred 集合の green が当該 tree で記録済み」を要求（無ければ Stop block）。
- **D key 正規化**: ledger key の比較で flag 順・`--quiet`・`| tail` を吸収。正規化不能は同一視しない。
- **E テストファイル増加の上限**: [[test]] 集約は `--test` 指定（testscope 規則 4）と衝突するため採否は**未決 Q3**。
  reach_hash 方式なら「ファイル数が増えても実行されるのは変更に到達する test だけ」となり、E の必要性自体が下がる可能性がある
  （これは予測。T3 の測定結果で判断）。

### phase（実装順 = 番号順。**T1 が最優先**）

**S2-T1 `donegate-testchanged-fix`（最初に直す）**
- touched_files: `scripts/test-changed-crates.sh`（:178 の whole-crate `cargo test -p <crate>`）、`crates/donegate/src/`（`test-changed` 周辺）、
  `crates/donegate/tests/testchanged_cost.rs`、donegate の version 3 ファイル lockstep
- done_criteria: (1) `test-changed` の実行ごとに (crate, 所要時間, 実行数, tree hash, 結果) を測定 log へ記録（[F]: transcript に出ず費用未測定）。
  (2) 同一 tree で testscope が green を記録済みの target は再実行しない（tree hash key、testscope と ledger 共有）。
  (3) 記録なし・ledger 読込不能・tree hash 取得不能は従来どおり実行。この段階では call-graph 未使用（T3 で reach_hash に置換）。
- RED: ①targeted green 済み tree で Stop → whole-crate 実行 0 ②tree が変わっていれば実行 ③ledger 破損で実行（スキップしない）
  ④失敗は block のまま ⑤測定 log が書けないとき判定は不変で write-failure 件数が増える。
- fail-closed: スキップは「同一 tree の green を**観測できた**」ときだけ。

**S2-T2 `testlog`**（testscope 側の測定 log）
- touched_files: `crates/condukt/src/testscope.rs`、`crates/condukt/src/testscope/rerun.rs`、`crates/condukt/tests/testscope_testlog.rs`、
  condukt の version 3 ファイル lockstep
- done_criteria: `testscope-confirm` が `(command 正規形, tree hash, duration, 結果, task id, selection=graph|fallback|full)` を
  `~/.condukt/testlog/<run>.jsonl` に追記。T1 の log と同一形式。log 書込失敗は表面化し、deny/allow は log に依存しない。
- RED: ①実行 1 回で 1 行 ②log 先が書けないとき deny/allow 不変・failure 件数増 ③失敗テストは result=fail で記録。

**S2-T3 `callgraph-selection`（中核。依存 T2）**
- touched_files: `crates/harness-core/src/callgraph.rs`（reach 計算・reach_hash 追加）、`crates/condukt/src/testscope/packages.rs`、
  `crates/condukt/src/testscope.rs`、`crates/harness-core/tests/callgraph_reach.rs`、`crates/condukt/tests/testscope_reach.rs`、
  harness-core と condukt の version bump（harness-core は Cargo.toml のみ）
- done_criteria: `reach(T)` = T から `callees_of` で閉包し、到達した定義の本文 + 依存ファイル（上記規則の `include_*!`・fixture・`build.rs`・
  Cargo.toml/lock・参照 env/設定）を hash。`reach_hash` が前回 pass と同一のテストは実行を拒否（理由と前回 pass の記録を逐語表示）。
  graph `Undetermined` / 混入不能依存の疑い → テストは実行（fallback は log に理由つき）。
- RED: ①到達集合に無い関数の変更 → hash 不変 → 当該テストは拒否 ②到達集合内の関数 1 つの変更 → hash 変化 → 実行
  ③`include_str!` 先 fixture の変更 → hash 変化 ④graph load 失敗 → 実行（fallback、log に記録）⑤既知の過小近似ケース
  （trait dispatch・マクロ生成呼び出し）の fixture を用意し、**検出不能なら常に実行側**に倒ることを assert（graph が欠けたまま
  「不変」と判定しない）⑥前回 fail の key は pass 扱いにならない。
- fail-closed: 判定不能・未立証 = 実行。精度の限界は README に列挙し、未知の限界を発見したら RED として足す。

**S2-T4 `ledger-key-normalize`（D）**
- touched_files: `crates/condukt/src/testscope/rerun.rs`、`crates/condukt/tests/testscope_keynorm.rs`
- done_criteria: flag 順違い・`--quiet`・`| tail -n 5` 付与が同一 key。`--test` 集合が違えば別 key。
- RED: ①flag 順違いが同一 tree で deny ②`| tail` 付与で deny ③target が 1 つでも違えば deny しない ④パース不能は key を作らない
  （他規則は従来どおり）。

**S2-T5 `testscope-holes`**
- touched_files: `crates/condukt/src/testscope.rs`、`crates/condukt/tests/testscope_holes.rs`
- done_criteria: `testscope.rs:149-157` 列挙の穴のうち静的に判定できるもの（`--manifest-path`、`git -C`、`--cmd` 無し tdd）を既存規則の対象にする。
  静的に解けない形（source したスクリプト）は deny/ask に倒し理由を逐語表示。
- RED: 各形が素の full-suite と同じ verdict／静的に解けない形は Allow にならない。

**S2-T6 `completion-deferral`（A。依存 T3、Q3 決定後）**
- touched_files: `crates/condukt/src/testscope.rs`、`crates/condukt/src/state.rs`（phase。無ければ該当ファイルに読替）、
  `crates/donegate/src/`、`crates/condukt/tests/testscope_deferral.rs`
- done_criteria: deferred target は phase=completion 以外で deny。completion で 1 回だけ許可、以降は ledger で deny。completion ゲートは
  deferred 集合の green（tree hash 付き）を要求。
- RED: ①implementation phase で deferred → deny ②completion で初回 allow・2 回目 deny ③phase 判定不能 → 後ろ倒ししない
  ④deferred 未実行のまま Stop → block。
- fail-closed: 未実行の deferred を「検証済み」と読ませない（Stop/merge で証跡を要求）。

**S2 KPI（T1/T2 の log から。いずれも導入前後を同じ式で比較）**: **変更あたりのテスト壁時間**、**変更あたりの実行テスト数**、
同一 target の再実行回数（[F] 基準: 約 14.6 回/target）、donegate `test-changed` の費用（初めて測る）、
call-graph fallback 率（selection=fallback の割合。無言発動 0）、graph 判定で拒否したが後に当該テストが fail した件数（過小近似の検出。目標 0）。**基準値は [F]、改善目標値は設定せず測定後に人間が決める**（未決 Q5）。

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
3. 変更提案。優先順位: **型/コンパイルエラー > hook/gate > test > skill > prose**（prose は a〜d で解決できない理由を要する）
4. 独立 RED（別 Agent・別モデル、F→P オラクル）
5. worktree で実装（sonnet）、opus が verify
6. held-out replay で評価（時間分割 corpus、FP/FN、kill-rate）。evaluator と corpus は hook で書込み保護
7. 緩和系は人間批准。厳格化は verify 後に batch auto-merge 候補（線引きは未決 Q4）
8. merge 後に効果追跡。**改善が無ければ revert 候補**

### データ源（[F]）

blastguard `blocks.jsonl`（19.5MB。Ask learning は 17 allow / 1 deny promotion、new_promotions 0）、done backlog（未採掘）、
session transcripts、session-insights の record（130 notes、読み戻し無し）、difflog（1,435 n…[F] 原文のまま。再測定してから使う）、
tdd proofs（gate 用のみ）、`.overwatch` 台帳。**record-audit は 2026-11-19 以降 stale**（[F]）。ledger 化の前に各源の
パス・形式・サイズ・保持を task 内で測り直す（数字は継承しない。§3）。

### phase

**S3-O1 `observation-ledger`**
- touched_files: `crates/harness-core/src/optimizer/ledger.rs`（新規）、`crates/harness-core/src/lib.rs`、`crates/harness-core/tests/optimizer_ledger.rs`、
  `crates/harness-core/Cargo.toml`
- done_criteria: 読み取り専用 reader（各データ源を共通 `Observation` に正規化）。ledger 本体は append-only で、書き込み側 API は
  観測 hook 専用モジュールに限定。読めない源は `Undetermined` として結果に残す（空集合で返さない）。
- RED: ①壊れた行を含む源で `Undetermined{reason}` が返り件数が表示される ②空の源（読めて 0 件）と読めない源が別の値
  ③reader が書き込み API を持たない（コンパイル時に不可能であることを trybuild 相当で assert）。
- fail-closed: 採掘結果の「該当無し」は全源が `Known` のときだけ。1 源でも `Undetermined` なら結論は `Undetermined`。

**S3-O2 `write-protect-evaluator`**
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

**S3-O4 `heldout-replay`**（依存 O1）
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
  変更は**人間批准待ち**。`tightening` のみ auto-merge 候補（最終的な線引きは未決 Q4）。
- RED: ①ゲートの deny 行削除・閾値緩和・allow 行追加 → loosening ②テスト削除・`#[ignore]` 追加 → loosening ③判別不能な diff → undetermined
  （auto-merge に載らない）④evaluator パスの変更は常に批准待ち。
- fail-closed: 分類器の panic/不能は undetermined。**ゲート緩和件数の目標は 0**（KPI）。

**S3-O7 `effect-tracking-revert`**（依存 O5）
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
  増加は同量の archival と対にする。予算: CLAUDE.md ≤200 行、MEMORY.md ≤200 行 / 25KB（[R]: Claude Code が MEMORY.md を読むのは先頭 200 行 / 25KB）。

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
- done_criteria: 対象ディレクトリの全 memory を検査。status 無し・未知値・`enforced_by` が実在しない・`supersedes` が実在しない・
  handoff に `expires` 無しはエラー。pre-commit に配線。**memory 本体は repo 外**（`~/.claude/projects/.../memory/`）なので、
  検査対象パスの扱いは未決 Q8。
- RED: 各違反 1 件ずつで非0終了／正常は 0／memory ディレクトリ不在・読めない場合は**非0**（空集合を合格にしない）。
- fail-closed: パース不能ファイルは違反として列挙。

**S4-M2 `prose-budget-check`**
- touched_files: `scripts/check-prose-budget.py`（新規）、`scripts/prose-budget.baseline`、`scripts/tests/test_check_prose_budget.py`、
  `.githooks/pre-commit`
- done_criteria: CLAUDE.md 行数、MEMORY.md 行数・バイト、memory ファイル数を測る。**初期は baseline 方式（現状を上限に固定、増加は
  block、減少のみ許可）**で ≤200 行 / 25KB への段階的是正を強制する（ratchet か即 hard かは未決 Q9）。増加は archival と対でなければ block。
- RED: ①baseline 超過 → block ②baseline 以下 → pass ③baseline ファイル欠落・parse 不能 → block ④巻き戻し（baseline を緩める commit）が
  loosening として検出される。
- fail-closed: 測定不能は block。baseline の緩和は人間批准（S3-O6 と同規則）。

**S4-M3 `memory-backfill`**（依存 M1）
- touched_files: memory 全ファイルの frontmatter（repo 外）。実行主体・批准手順は未決 Q8
- done_criteria: 89 ファイルへ `status` を付与。失効（handoff 等）は `archived` へ。強制コードがあるものは `enforced_by` を記入。
  判断が要るものは一覧にして人間に返す（Agent は自己判断で archive しない）。
- RED: M1 のチェッカが全 memory で 0 終了。archive した項目の逐語 evidence が archive 先に存在する（diff で内容欠落なし）。

**S4-M4 `usage-evidence-archival`**（依存 S1-U4、S3-O1）
- touched_files: `scripts/memory-usage-evidence.py`（新規）、`scripts/tests/test_memory_usage_evidence.py`
- done_criteria: item ごとに最終参照日・起こした block/是正の件数を出し、未使用かつ未違反が N 日を超える item を archive **候補**として出力
  （自動 archive はしない）。測定日が N に満たない期間は `unmeasured`。
- RED: ①参照のある item は候補にならない ②測定日不足 → `unmeasured` ③archive 候補に元の逐語本文と evidence が付く。
- fail-closed: 利用 telemetry が欠落した期間を「未使用」と読まない。

**S4-M5 `promotion-detector`**（依存 S3-O3）
- touched_files: `scripts/promotion-candidates.py`（新規）、tests
- done_criteria: 同一是正が ≥2 session で再発し、述語化の入力（block 理由・再現コマンド）が揃うものを hook/gate 昇格候補として出力。
  述語にできないと判定したものは `untestable` で ask 一覧へ。
- RED: ①2 session で候補 ②1 session では候補にならない ③述語化に必要な入力が欠ける → `untestable`（黙って捨てない）。

**S4-M6 `handoff-expiry`**（依存 M1）
- touched_files: `scripts/check-memory-frontmatter.py`、tests
- done_criteria: `status: handoff` かつ `expires` 超過は pre-commit で警告ではなく**エラー**（archive か延長理由の記録を要求）。
- RED: expires 過去 → 非0、未来 → 0、expires 欠落 → 非0。

**S4 KPI**: CLAUDE.md / MEMORY.md の行数・バイト、memory の active 比率、昇格数、archival 数と revival（復活）数、
ゲート緩和件数（0）。

---

## 未決事項（本書では決めない。人間の裁定待ち）

- **Q1** usage report CLI の置き場（gauge の subcommand か、独立 plugin か）。
- **Q2** 日数パラメータ: usage 保持日数、archival の N 日（[R] 初期 60 は観測値でない）、effect tracking の window 長。測定後に確定するか、先に仮置きするか。
- **Q3** [[test]] 集約（テストファイル増加の抑制）と `--test` 指定（testscope 規則 4）の衝突（[F]）。集約するなら target 指定の方式をどう保つか。
  あわせて「aggregate / integration target」をどう宣言するか（manifest 属性・命名規約・condukt task の項目）。
- **Q4** どの変更を auto-merge、どれを批准必須にするか。厳格化の auto-merge の範囲、`undetermined` の扱い、test 追加のみは auto か。
- **Q5** S2 の改善目標値（[F] は基準のみ。目標は測定後）。
- **Q6** `docs/DESIGN-ai-optimizer.md` を別文書として残すか、本書 S3 に一本化するか。
- **Q7** S3-O2 の書込み保護の置き場（blastguard は command safety のみ。専用 gate crate を作るか、別 plugin に載せるか）。
- **Q8** memory 本体は repo 外。frontmatter の検査・backfill をどの主体・どのパスで行うか（repo 内ミラーを持つか、SessionStart で検査するか）。
- **Q9** prose 予算の強制方式（baseline ratchet か即 hard か）、CLAUDE.md の 334 行（[F]）を 200 行にする移行手順。
- **Q10** [M] の fugu-router 統計は「cost が 9.3% の episode にしか載らない」等で S0 の人手介入率・コスト KPI の源として直接使えない。
  fugu-router 側の修正（進行中）を待つか、condukt run 記録から取り直すか。
- **Q11** call-graph 選択（S2-T3）の過小近似（trait dispatch・マクロ・generics）を許容する範囲。字句 graph のまま「判定不能=実行」で運用するか、
  parser 型の graph（rust-analyzer 等）を導入するか。導入すると外部依存になるため §7 に従い local 実行可能なものに限る。
- **Q12** reach_hash に混ぜる「実行時に読む env/設定」の宣言方法（テスト側の注釈か、静的検出か）。
