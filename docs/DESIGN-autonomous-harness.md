# DESIGN — autonomous-harness（ハーネス自身の開発を自律化する S0 ロードマップ + S1〜S4・S6〜S8 の 7 仕様 + S5 ポインタ）

状態: 設計案（2026-12-06、未実装・未批准）。実装は本書の各 phase を 1 condukt task として行う。

## 目的と読み方

最終目標: **ハーネス自身の開発が自律で回る**こと。人間は「prose・ゲート緩和・evaluator の変更」の批准だけを行う。
本書は S0（ロードマップ）と S1〜S4・S6〜S8（7 仕様）を 1 文書にまとめる（S5 は別 run へのポインタのみ）。各 phase は condukt task 1 つに収まる大きさで、
`id` / `touched_files` / `done_criteria` / RED テスト / 判定不能時の fail-closed 挙動を持つ。

- 出典略号: **[F]** = scratchpad `findings-tests-inventory.md`（main rev f2902b30d / 59e2cdfa2、2026-12-06 測定）、
  **[R]** = `research-self-improve.md`（2026-12-06 subagent 調査。「confirmed」は abstract/公式ページ取得済みのみ）、
  **[M]** = `fugu-measure.json`（fugu-router 統計監査、2026-12-06）、
  **[I]** = Ask 学習ループの調査 subagent の実測（2026-12-06。memory `ruling-20261206-ask-learning-restore` に数字のみ記録。**測定コマンドは記録されていない**ので S6-4 で測り直す）。**数字は必ず出典を併記**し、本書は新しい数字を作らない。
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
S6-1 / S6-2（Ask 学習ループ復旧。S1〜S5 のどれにも依存しない）─▶ S6-3 ─▶ S6-4 ─▶ S7-D2
S7-D1（断片化検出器）─▶ S7-D2 ─▶ S7-D4 ／ S7-D3 は S3-O2/O4（Q7）待ち
S8-K1 ─▶ K2 ─▶ K4 ／ K1 ─▶ K3 ／ K1 ─▶ K5（S3-O5 の proposal が消費者）
S0-1（KPI report）は S1-U4 と S2-T2 の後
```

**S6〜S8 の着手位置（ユーザー裁定 2026-12-06）**: **S6-1（relay の本物の Ask）と S6-2（batch review）は S2-T1 の直後**に入れる
（学習ループが死んでいる間は同種の Deny が積み上がり続けるため）。**S7-D1（検出器）は、blastguard への shape 単位の個別修正を追加する前**に入れる
（個別修正が断片化を増やす側に働くため）。S8 は S3-O1 の reader と S3-O5 の後が自然だが、K1・K2・K5（log 由来のみ）は先行可。

**着手順の更新（ユーザー裁定 2026-12-07）**: 自律化は「必要なログの書き出し」から始める（ユーザー発言「必要なログの書きだしからだと思っているけど」→「1からすすめて」）。
よって **S1-U1 → S1-U2 を先頭**に置き、その後に下の 2026-12-06 の順（S2-T1 以降）を続ける。ログ（書く）→ 横断 reader（S3-O1、引く）→ 知識検索（S8-K2/K5、使う）の順。
S1-U1 の実装は既存の `harness_core::usage`（transcript のトークン集計）と名前が衝突するため、モジュール名を **`harness_core::usage_log`**（`crates/harness-core/src/usage_log.rs`）とする。

旧・実装着手順（ユーザー裁定 2026-12-06 で **S2 を最優先**。2026-12-07 の上記で S1-U1/U2 が前に入った）: **S2（T1 → T2 → T3 → T4〜T8。ただし T1 の直後に S6-1 / S6-2 / S7-D1 を挟む）** → S1（U1〜U5）→ S4 M1〜M3 → S3 → S4 M5〜M7 → S0-1（M4 は Q8 待ち）。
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
- touched_files: `crates/harness-core/src/usage_log.rs`（当初案 `usage.rs` は既存モジュールと衝突。2026-12-07）、`crates/harness-core/src/lib.rs`、`crates/harness-core/tests/usage_log_writer.rs`、
  `crates/harness-core/Cargo.toml`（version micro bump）
- done_criteria: `usage::record(Event) -> Result<(), UsageError>`（`#[must_use]`）。ファイル作成・append・日付 rotation。
  呼び出し側が失敗を無視する場合でも write-failures が加算される。
- RED: ①書き込み先が読み取り専用ディレクトリ → Err かつ write-failures 加算 ②並行 8 スレッド append で行が壊れない
  ③スキーマに command/prompt フィールドが存在しない（型レベル + serialize 結果の assert）④ write-failures も書けない → Err を返し stderr 出力。
- fail-closed: 書けないことを成功にしない。`record` の戻り値を捨てるコードはコンパイル警告（must_use）。

**S1-U2 `usage-wire-entrypoints`**（依存 U1）
- touched_files: `crates/harness-core/src/hook.rs`、`crates/harness-core/src/gate/run.rs`、`crates/harness-core/tests/usage_entrypoints.rs`、
  `crates/harness-core/Cargo.toml`
- **改訂（ユーザー裁定 2026-12-07）**: 共有ラッパーはゲートの allow/block を観測できない（body が判定を自分で stdout に書き、多くは自分で exit する）。
  よって記録は「入口で `outcome=invoked`、body が panic したら `outcome=panic`」の 2 種に限る（`invoked` を allow と読まない）。
  `run_hook(f)` は名前を持たないため記録せず、名前付きの `run_hook_named(name, f)` を追加して記録はそちらで行う（呼び出し側は順次移行。
  未移行分の欠落は U4 が `unmeasured` として見せる）。`run_posttooluse_guarded` も対象（`kind=posttooluse`）。
  記録先は `HARNESS_USAGE_DIR`（非空なら常にそこ）→ debug ビルドは記録しない（テスト実行で利用回数を水増ししない）→ release ビルドは `~/.harness/usage`。
  記録失敗は `write-failures` と stderr のみに出し、stdout（判定 JSON の経路）には一切書かない。
- done_criteria（当初案）: `run_guarded` / `run_pretooluse_guarded` / `run_hook` が body 実行前後に 1 回ずつ記録。**判定結果（exit code / JSON）は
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

キーは frontmatter の **`metadata:` の内側**に置く（2026-12-13 裁定 Q2。トップレベルの `enforced_by` は不適合）。
`enforced_by` は単一値またはリスト。各項目は 1 行文字列で `<kind> <target>` または `<kind>:<target>`
（kind は `mechanism` / `backlog` / `doc`。区切りは kind 直後の最初の空白か `:` の早い方。target 内の `:` は許す）。
`mechanism:<file[:line] | hook 名>`、`backlog:<8 桁以上の 16 進 id>`、`doc:<repo 相対パス[#fragment]>`。
`doc` は `#fragment` を除いたファイルの実在だけを検査する（見出しの実在は検査しない）。
置換は `status: superseded` + 空でない `supersedes`。新キー `enforcement` は設けない。
書き込み時の検査は `crates/memgate`（PreToolUse）。検査するのは宣言した対象の書き込み時点の実在までで、
その mechanism が実際に強制しているかは検査しない。

```yaml
metadata:
  status: active | superseded | archived | handoff
  supersedes: [<file>]                    # status=superseded では必須
  enforced_by: mechanism:<file:line | hook 名>   # または backlog:<id> / doc:<path>。リスト可
  expires: YYYY-MM-DD                     # status=handoff では必須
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

### S5 拡張. fugu-router ↔ backlog 連携（あとから「モデル選択は最適だったか」を検証できる記録）

依頼（ユーザー 2026-12-06、memory `ruling-20261206-fugu-backlog-linkage`）: fugu-router のレコードから **backlog のどの作業か**を参照でき、
1 item が複数 subagent に分割されたときは**それぞれの分担**と**モデル選択（何を選び、なぜか）**を参照でき、あとから最適だったかを検証できること。
**連携が不明なものは `unlinked` と記録し、推測で埋めない**（title 一致で「たぶんこれ」と結ぶのも推測）。本節は S5 の修正 run（run-20261206-015116-85015。agent_id と token の記録を既に追加済み）の**上に積む**。

#### 現状（コードで確認。2026-12-06）

- `crates/fugu-router/src/subagent.rs` の `agent-record` は `store::Episode`（`crates/fugu-router/src/store.rs`）を作る。`agent_id`・`tokens_input` / `tokens_output` /
  `tokens_cache_read` / `tokens_cache_creation`・`model`・`model_choice`・`role`（subagent 記録では固定で `"worker"`）・`outcome`（`unscored` で書き、後から確定）を持つ。
  token が読めないときは `tokens_*` を absent のままにする（0 にしない）。
- `Episode` に **backlog item id・condukt run id・task id のフィールドは無い**（`grep -cE 'run_id|task_id|backlog' crates/fugu-router/src/store.rs` は **3 件**。測定 2026-12-06、rev 056efd0e0。
  3 件とも doc コメント（44・53・234 行目。いずれも別件の backlog 参照）で、フィールドは存在しない）。
- `Episode` には `suggested_model` / `route_basis` / `route_confidence` / `route_rationale`（routing 時の根拠。計測専用）はあるが、**policy clamp や override が掛かったか**を表すフィールドは無い。
  選択の理由は `model_choice` 文字列に限られる。
- backlog id の運搬: `crates/condukt/src/claim.rs` の `ExecutionEntry.backlog_id` は claim と backlog の **title 一致 join**（`join_execution_state`、コメントに
  「hashkeys are opaque to the backlog」）で得た推定値で、一致しなければ `None`。`crates/flow` / `crates/autoflow` / condukt の skill / src を `backlog_id|backlog id|backlog-id|backlog_task` で
  grep しても、**flow → condukt へ構造化された backlog id を渡す経路は見つからなかった**（未確認ではなく grep 0 件。ただし grep は網羅の証明ではない）。
  一方 condukt の commit には `Condukt-Task: <run-id>/<task-id>` trailer があり、run / task は機械的に引ける。
- したがって「backlog item ↔ run/task」は**今は title 推定でしか結べない**。S5 拡張の最初の仕事は推定でない結び付きを作ること（F1）。

#### 設計

- 連携は 2 値: `Linked{backlog_id, run_id, task_id}`（運搬された id を使ったもの）/ `Unlinked{reason}`（id が運搬されなかった・読めなかった）。
  「推定」値は**作らない**（title join の結果は記録に使わない）。報告では `Unlinked` を件数で出し、黙って捨てない。
- **過去の記録は `undefined` のまま（ユーザー裁定 2026-12-06）**: 連携が記録されていない・見つからない既存 episode は `undefined` とし、
  **backfill・再構築の phase は作らない**。連携は新しい記録が出荷された時点から始まる。報告では過去分を **`undefined`（件数付き）** と表示し、0 や推測値にしない。
  `Unlinked{reason}` は「出荷後の記録で id が運搬されなかった」場合、`undefined` は「出荷前の記録で連携フィールド自体が無い」場合で、混ぜない
  （連携フィールドの有無で機械的に区別する。F2 の RED）。
- 分割された subagent の分担は episode 単位で `role`（`test-author` / `implementer` / `verifier` / `rework` / `interpreter` 等。値の集合は F2 で確定）・`task_id`・`attempt`
  （rework の通し番号）を持つ。
- モデル選択の「なぜ」は `choice_basis`（`suggested` / `policy-clamp` / `override` / `unknown`）と、clamp・override 前の `suggested_model` を並べて残す。`unknown` は `unknown` のまま。

#### phase

**S5X-F1 `backlog-id-handoff`**（最初。これが無いと以降は全部 `Unlinked`）
- touched_files: flow が backlog item を取って condukt を起動する側（`crates/flow/` の skill / 該当 src）、condukt の run 作成・run state（`crates/condukt/src/`）、tests。
  どのファイルかは実装時に確定（本書で推測しない）。peer と衝突したら `needs-serial`
- done_criteria: flow が取った backlog item の id を condukt の run / task 作成時に**構造化フィールドで**渡し、run state に保存する。backlog 由来でない run は
  フィールドが無い（= 後段で `Unlinked{reason:"not-from-backlog"}`）。
- RED: ①id 付きで起動した run の state に id が残る ②id 無しで起動 → フィールド無し（空文字や 0 を入れない）③id が backlog に存在しない → run は進むが警告し、
  `Unlinked{reason:"id-not-found"}` ④title が同じ別 item があっても id で結ぶ（title を使わない）。
- fail-closed: 運搬できない・読めないときは id を捏造せず `Unlinked`。

**S5X-F2 `episode-linkage-fields`**（依存 F1。S5 修正 run が merge 済みであること）
- touched_files: `crates/fugu-router/src/store.rs`（`Episode` に `backlog_id` / `run_id` / `task_id` / `attempt` / `choice_basis` を `serde(default, skip_serializing_if)` で追加。旧レコードは読める）、
  `crates/fugu-router/src/subagent.rs`、`crates/fugu-router/tests/`（新規 fixture）
- done_criteria: `agent-record` が run state から id を読んで書く。読めない場合は **`linkage: unlinked` と reason** を書き、フィールドを推測で埋めない。`role` を subagent 記録で
  `"worker"` 固定にせず、condukt の task 種別から決める（決められなければ `unknown`）。
- RED: ①run state に id があるとき episode に載る ②run state が無い・読めない → `unlinked`（reason 付き。0 や空文字でない）③旧形式の jsonl が読め、連携フィールドの無い行は `undefined`（`unlinked` でも 0 でもなく、書き換えもしない）
  ④同一 backlog item の 3 subagent（test-author / implementer / verifier）が別 `task_id`・`role` で記録される ⑤`choice_basis` が取れないとき `unknown`（`suggested` にしない）。
- fail-closed: 連携の欠落は「リンク無し」と明示。集計側で 0 件扱いにしない。

**S5X-F3 `choice-basis-capture`**（依存 F2。モデル policy の表は `ruling-20261206-model-policy` で harness_core に一本化されている前提。実体のパスは実装時に確認）
- touched_files: `crates/fugu-router/src/subagent.rs`、`crates/condukt/src/`（policy clamp を適用する箇所が理由を task 記録に残す）、tests
- done_criteria: suggested_model・policy clamp 後・override 後のモデルと、どれが効いたか（`choice_basis`）が task 記録に残り、F2 の episode に伝わる。
- RED: ①suggested=sonnet、policy で opus に clamp → `choice_basis=policy-clamp`、suggested が残る ②override 指定 → `override` ③clamp 有無が不明 → `unknown`。

**S5X-F4 `optimality-report`**（依存 F2, F3。読み取り専用）
- touched_files: `crates/fugu-router/src/main.rs`（subcommand 追加。または `stats.rs`）、`crates/fugu-router/src/stats.rs`、`crates/fugu-router/tests/optimality_report.rs`（新規）
- done_criteria: `fugu-router optimality-report --backlog <id>`（提案名）が、その item に `Linked` な全 episode を結合して表示する。**各 subagent の行**: role / task_id / attempt /
  model / `choice_basis`（選んだ理由）/ cost / tokens / outcome。cost が載っていない行は `unmeasured`（0 にしない）。
  **「安い tier でも通ったか」の列**: 同じ role・近い規模（比較軸は Q19）の他 item で、より安い tier が pass した件数 / 試行件数を出す。
  標本が閾値（Q19）未満なら `insufficient-sample`（「安い tier でも通った」とも「通らなかった」とも書かない）。結論欄は「最適」と断定せず、
  **観測された事実（各行・件数）だけ**を並べる。
- RED: ①3 subagent に分かれた item で 3 行 + rework 行が出る ②`Unlinked` の episode は item に混ぜず、別セクション `unlinked: N` で件数表示。連携導入前の episode は `undefined: M` として別枠で件数表示（item に紐付けない・0 にしない・title 等で推測しない） ③cost 欠落行は `unmeasured`
  ④標本不足は `insufficient-sample`（pass 率を出さない）⑤該当 item の episode が 0 件 → 「記録なし」（成功と読ませない）⑥outcome が `unscored` の行は pass に数えない。
- fail-closed: 結合に使うのは `backlog_id` の完全一致だけ。title・時刻の近さで結ばない。

**S5X-F5 `linkage-coverage-kpi`**（依存 F2）
- touched_files: `scripts/autonomy-kpi.py`（S0-1 に行を足す）、`scripts/tests/test_autonomy_kpi.py`
- done_criteria: backlog 由来の run のうち `Linked` な episode の割合を表示。連携導入前の episode は分母に含めず `undefined`（件数表示。補完しない）。
- RED: ①全て unlinked → 0% と表示し `unmeasured` と区別 ②導入前 episode は分母外で `undefined: N` と件数表示 ③源が読めない → `unmeasured`。

**S5X KPI**: Linked 率（F5）、`unlinked` の reason 別件数、`choice_basis=unknown` の割合、optimality-report で `insufficient-sample` になった割合。

---

## S6. 学習ループの復旧と cross-session 採掘（Ask → 人間の yes → learned Allow）

> **廃止済み（ユーザー裁定 2026-12-14 「廃止する (推奨)」）。** Ask 学習そのものを廃止した（overwatch `ask-learn` + Stop hook = phase 1、blastguard `learned_overlay` / `learned.rs` / `askrules/` / `harness_core::asklearn` = phase 2）。使命フィルタ（`mission::apply`）が全 Ask を learned 参照より前に Allow/Deny へ解決するため learned 経路は到達不能だった。以下の S6 の記述は履歴であり現行の挙動ではない。

### 位置づけ（ユーザー裁定 2026-12-06、memory `ruling-20261206-ask-learning-restore` / `blastguard-ask-learning`）

目的は「Ask されて人間が yes にしたものは、そもそも Deny にすらしない。自律的に学習し・更新し・適用する」こと（原文は memory）。
個別の問題として処理せず**仕組み**で解く。S6 はその仕組みのうち「yes が学習器に届く経路の復旧」と「過去 session 横断の採掘」を担う。
**S7（統合 optimizer）が「届いても学習できない shape を減らす」側**を担い、両者は独立に着手できる。

### 現状（[I] = 2026-12-06 の調査 subagent の実測。**測定コマンド自体は memory に残っておらず、本書では再現できていない**。S6-4 / S7-D2 で測り直す）

- `crates/blastguard/src/main.rs` の FINAL OVERLAY（856 行目〜。コメントに user ruling 2026-12-04 を引く）は、残った Ask をすべて
  `overlay_site::FORMER_ASK`（`crates/blastguard/rules/pipeline_overlay.toml` の `overlay-former-ask-to-deny`）経由で Deny にし、
  block log には `DecisionKind::AskHardenedToDeny`（`crates/harness-core/src/blocklog.rs`、文字列 `ask-hardened-to-deny`）で残す。
  **main の対話 session も例外でない**。[I]: そのため約 0.2.1236 以降、人間の yes は `overwatch ask-learn`（`crates/overwatch/src/ask_learn.rs`。
  decision_kind が ask の対話 Ask だけを入力にする）に届かない。実際に feed しているのは旧版 session（0.2.1005 / 0.2.1086）だけ。
- [I]: resolved outcome 684 件、承認された一意 shape 574 件に対し `~/.blastguard/learned/table.json` は Allow 17 / Deny 1。
  `allow_permitted()`（`crates/harness-core/src/asklearn.rs:199-201`。`!target_class.never_allowed() && !has_unresolved_verb()`）が弾いた最大の理由が
  **`s4-undetermined` の 489 件**（shape の verb に未解決トークンが残る）。「batch review 用に記録」は書かれているが**消費者が無い**。
- 再 run の紐付けは既にある: `relay_denial_annotation`（`main.rs:899`）が `harness_core::relay::mark_denied`（`crates/harness-core/src/relay.rs`）で、
  main の Deny が relay 済み subagent Ask の再実行かを照合する。ただし**照合は Deny が確定した後で、verdict を変えられない**。

### 設計

1. **relay の再実行は main で本物の Ask を出す（S6-1）**。FINAL OVERLAY の前に「この Bash 呼び出しが pending な relay entry と一致し、
   かつ main の対話 session（subagent / flow driver / headless でない）」を判定し、一致時だけ Ask をそのまま出す。subagent・driver・headless は
   従来どおり Deny（裁定）。**system harm と gate 自身のファイル（`TargetClass` の `never_allowed()` 側）は Ask にも学習にも載せない**。
   yes は即座に学習する（1 approval / 0 decline → Allow、`blastguard-ask-learning` 2026-12-04 裁定）。
2. **過去 session 横断の batch review（S6-2）**。`~/.blastguard/blocks/blocks.jsonl` から全 session 分の `ask-hardened-to-deny` を shape 単位に束ね、
   人間に一覧を出して yes/no を聞き、結果を **provenance = manual** の `OutcomeRecord`（`asklearn.rs`）として
   `~/.blastguard/learned/state.json` に書く。現在の `OutcomeRecord` に provenance フィールドは**無い**ので追加する（S6-2 の touched）。
3. **学習器の入力を汚さない（S6-3）**。ハーネス自身の bin による呼び出しが deny されたログを「人間の decline」と読まない。
   system harm・gate-self は学習対象から除外（既存挙動を RED で固定）。
4. **undetermined は人間の yes があってもそのままでは学習しない**（`allow_permitted()` の維持）。減らす手段は shape 側の解決（S7）であって、緩和ではない。
   S6-2 は undetermined shape を「yes 不可・S7 キュー行き」の別枠で表示する。

### phase

**S6-1 `relay-real-ask`**（**S2-T1 の直後に着手**。ロードマップ参照）
- touched_files: `crates/blastguard/src/main.rs`、`crates/harness-core/src/relay.rs`（読み取り専用の照合関数を追加。`mark_denied` と違い記録しない）、
  `crates/blastguard/rules/pipeline_overlay.toml`（site を足す場合のみ。規則はデータ、コードは例外）、`crates/blastguard/tests/relay_real_ask.rs`（新規）
- done_criteria: 上記設計 1。FINAL OVERLAY の直前で照合し、次を**すべて**満たすときだけ Ask を出力する。block log には
  通常の `ask` として残り、`ask_learn` の入力条件に合致する。
  (a) main 対話 + 非 system-harm + 非 gate-self。
  (b) **(command, cwd) が byte 単位で完全一致**（`crates/harness-core/src/relay.rs` の `mark_denied` と同じ規則。正規化・trim・部分一致をしない）。
  (c) 一致した行が**この session 自身の queue ファイル**にある（他 session のファイルの行は対象外）。
  (d) その行の `relay::provenance` が **`Verified`**（queue dir は信頼境界ではない。`relay.rs` の "Trust boundary"、backlog #1808）。
  `Refuted` と `Undetermined` は Deny のまま（`Undetermined` を `Refuted` や `Verified` に潰さない）。
- RED: ①Verified な pending relay と (command, cwd) 完全一致する main 対話の Ask → Ask が出る ②一致しない Ask → 従来どおり `ask-hardened-to-deny`
  ③relay dir が読めない / parse 不能 → Deny（Ask にしない）④subagent・flow driver・headless は一致していても Deny ⑤system harm は一致していても Deny
  ⑥yes 後の fixture を `overwatch ask-learn` に通すと promotion が 1 件増える（end-to-end）
  ⑦**手書きで偽造した行**（`session_id` がファイルの session と食い違う、または `agent_id` に対応する subagent transcript が無い）→ Deny
  ⑧**別 session の queue ファイルにだけある行**（command, cwd は完全一致）→ Deny ⑨**near-miss**（末尾空白 1 文字・cwd の末尾 `/` 差・大文字小文字差）→ Deny
  ⑩provenance が `Refuted` → Deny、`Undetermined`（transcript_path 無し等）→ Deny（⑦〜⑩はいずれも Ask を出さず、block log は従来どおり `ask-hardened-to-deny`）
  ⑪**偽造した subagent transcript ファイル + 偽造した行の組**（`agent-<id>.jsonl` を作り、対応する行も手書きで queue に置く）→ Deny のまま。
  **この RED は Q23 の解決に依存する**: 現状の `provenance` 定義ではこの組は `Verified` になるため、Q23 が決まる（agent が書けない証跡へ移す、または別の検証手段を採る）までは
  この RED を GREEN にできず、(d) を含む S6-1 全体が Q23 でブロックされる。
- fail-closed: 照合が判定不能（IO・panic・複数一致の曖昧さ）なら Ask を出さず Deny。**Ask を増やす方向の変更なので、緩和ではなく「判定を人間に渡す」変更**であることを
  PR 説明に明記する（ゲート緩和件数 KPI には Ask 件数を別行で出す）。
- 依存: **技術的な依存は無い**（`S1〜S5` のどれにも依存しない。依存順序図と同じ）。**着手順だけ** S2-T1 の直後（ロードマップ。ユーザー裁定）。

**S6-2 `batch-review`**（S6-1 と独立に並行可。ロードマップ参照）
- touched_files: `crates/overwatch/src/ask_learn.rs`（もしくは同 dir の新規 `ask_learn_review.rs`）、`crates/harness-core/src/asklearn.rs`
  （`OutcomeRecord` に provenance 追加）、`crates/overwatch/tests/ask_learn_review.rs`（新規）、overwatch の skill / README
- done_criteria: `overwatch ask-learn review`（提案名）が ①全 session の `ask-hardened-to-deny` を shape 単位に集計して一覧（件数・session 数・サンプル command）を出す
  （読み取り専用） ②人間の回答（skill 側が AskUserQuestion で取得）を受けて provenance=manual の `OutcomeRecord` を state.json に追記する。
  追記は既存の ask-learn ロック下（`ask_learn.rs` の「another run holds the lock」経路）で行う。
  **人間の回答の証跡（必須）**: approval は、**session transcript（`~/.claude/projects/<slug>/<session>.jsonl`）内の、人間が答えた `AskUserQuestion` の tool_result に辿れる**場合だけ書く。
  回答レコードは `tool_use_id`（質問の id）と回答テキストを持ち、書込み前に transcript で ①その id の `AskUserQuestion` tool_use が在る ②同じ id の tool_result が在る
  ③回答テキストが tool_result の内容と一致する、の 3 点を機械照合する。照合できない回答ファイル、agent が自分で作った回答ファイルは**拒否**する（回答ファイルの存在は人間の yes の証拠ではない）。
- RED: ①shape key が読めない行は候補に出さず件数だけ表示（黙って捨てない） ②`allow_permitted()` が false の shape は yes を受け付けない
  （undetermined は S7 キュー枠） ③system harm / gate-self は一覧に出ない ④回答ファイルが壊れていれば何も書かない ⑤ロック取得失敗は書かずに非0 終了
  ⑥追記された record が既存の集計（1 approval → Allow）で Allow になる
  ⑦**transcript に該当 `AskUserQuestion` tool_result が無い回答ファイル**（id 不在・回答テキスト不一致を含む）→ 何も書かず非0 終了
  ⑧**agent が書いた回答ファイル**（手書きの JSON を直接渡す。transcript に対応する人間の回答が無い）→ 拒否。⑦⑧とも state.json は byte 単位で不変。
  ⑨transcript が読めない・parse 不能 → `Undetermined`（書かない。回答を信じる側に倒さない）。
- fail-closed: 一覧が作れない（blocks.jsonl 不在・読めない）は「候補 0 件」ではなく `Undetermined` 終了。自動 yes はしない。

**S6-3 `learner-input-hygiene`**
- touched_files: `crates/overwatch/src/ask_learn.rs`、`crates/harness-core/src/asklearn.rs`、`crates/overwatch/tests/ask_learn_hygiene.rs`（新規）
- done_criteria: 自バイナリ呼び出しの deny を decline として数えない。system harm / gate-self を学習しない既存挙動を RED で固定。「自バイナリ」の集合の定義は Q13。
- RED: ①自バイナリの deny を含む fixture で decline が増えない ②system harm の approve が来ても Allow に昇格しない ③gate-self（blastguard の learned table・rules）も同様
  ④自バイナリ集合が読めない → どれも decline に数えない側ではなく**学習しない側**（promotion 0、理由表示）。
- fail-closed: 集合が決まらない間は S6-3 全体をブロック（Q13）。

**S6-4 `cross-session-miner`**（依存 S6-2。S3-O1/O3 の reader を再利用）
- touched_files: `crates/harness-core/src/optimizer/ledger.rs`（S3-O1 が新規作成する reader に shape 集計関数を足す。O1 未 merge なら本 phase は待つ）、
  `crates/harness-core/tests/optimizer_shape_mining.rs`（新規）
- done_criteria: 全 session の block / ask / 回答を shape key で束ね、session 数・承認数・decline 数・直近 ts を出す。出力は S7-D2 の入力。
  Q20 の測定（684 / 574 / 489 の再測定）をここで一度行い、コマンドを本書に追記する。
- RED: ①1 session だけの shape は「再発」に数えない ②壊れ行は件数を表示 ③源が読めなければ `Undetermined`（空集合にしない）。

**S6 KPI**: 同一 shape の再発率（S0 の主指標に直結）、yes → learned Allow に到達するまでの session 数、promotion 数、
`never_allowed` / system harm の Allow 昇格件数（**目標 0**）、batch review の未回答件数。**学習器に届いていない期間は `unmeasured`**（0 にしない）。

---

## S7. ルール統合 optimizer（断片化した判定ロジックを検出して束ねる）

### 位置づけ

shape ごとのパッチ（`blastguard-d1-discard-functions-rules-only` の裁定が嫌った形）が積み上がると、同じ意図の述語が分散し、
学習器は shape を解決できず `s4-undetermined` に落ちる。S7 は**分散を決定論的に検出し、reason 別に集計し、RED 付き backlog を自動起票し、
flow で消化し、統合は verdict を保存する**ことを機械で担保する。LLM は名付け・要約だけで、数えるのは機械（S3 の制約と同じ）。

### 現状（[I] は S6 参照。以下のパスは 2026-12-06 に `ls` で確認）

- python 関連の判定が `crates/blastguard/src/detect/interpreter/` の `python_escape.rs` / `python_file.rs` / `python_literal_target.rs` /
  `python_written_files.rs` / `python_semantics.rs`（+ `python_semantics/`）に分かれて存在する。**「10 本以上の python 名述語」という依頼文言の数は未確認**。
  実数は S7-D1 が測る（本書は数字を作らない）。
- 規則の移行方針は `blastguard-rules-as-data-code-exception`（規則=データ、コードは例外）。`crates/blastguard/rules/*.toml` が既にデータ側の置き場。
- `allow_permitted()` が弾く [I] 489 / 574 は、統合で減らすべき対象の**基準線**（改善目標は測定後に人間が決める）。

### phase

**S7-D1 `fragmentation-detector`**（**blastguard の shape 単位の個別修正より前に入れる**。ロードマップ参照）
- touched_files: `scripts/detect-rule-fragmentation.py`（新規。置き場は Q15）、`scripts/tests/test_detect_rule_fragmentation.py`（新規）
- done_criteria: `crates/blastguard/src/detect/` 配下を**構文的に**走査し、同一ドメイン（例: interpreter 名）に対する述語・分岐の重複/分散を family 単位で列挙する
  （family 名・ファイル:行・述語数）。LLM・ヒューリスティックな意味推定を使わない（`gate-text-vs-code-via-parser` に従い、文字列/コメントとコードを parser で分離）。
- RED: ①同じ名前集合を 2 ファイルで判定する fixture が 1 family として出る ②コメント/文字列中の名前は数えない ③parse 不能ファイルは `Undetermined` として件数表示
  （「重複なし」と読ませない） ④走査対象 dir が無い → 非0。
- fail-closed: 検出器が落ちた・対象を読めない → 「断片化なし」ではなく `Undetermined`。

**S7-D2 `undetermined-reason-aggregate`**（依存 D1。S6-4 の出力を使う）
- touched_files: `crates/overwatch/src/ask_learn.rs`（reason 別集計の出力）、`scripts/file-consolidation-backlog.py`（新規。`backlog add` を呼ぶ）、tests
- done_criteria: `allow_permitted()` が弾いた shape を reason（`s4-undetermined` 等）別に集計。reason と D1 の family を突き合わせ、上位から backlog item を起票する。
  各 item は**再現する RED（shape の command と期待 verdict）を必須**とし、RED が作れない候補は起票せず「測れない」と表示する
  （`backlog-evidence-rules`: RED 無し = task 無し）。同一 family の重複起票をしない。
- RED: ①RED の無い候補は起票されない ②同 family を 2 回流しても item が 1 件 ③集計元が `Undetermined` なら起票 0 件ではなく `Undetermined` 終了。
- fail-closed: 集計不能を「候補なし」にしない。

**S7-D3 `replay-equivalence`**（依存 S3-O4 の held-out replay 基盤。evaluator 保護は S3-O2 / Q7 に従う）
- touched_files: `crates/harness-core/src/optimizer/replay.rs`（S3-O4 の追加分）、`crates/blastguard/tests/consolidation_equivalence.rs`（新規）
- done_criteria: `blocks.jsonl` の command 群（shape で重複排除）を統合の前後の blastguard に通し、**verdict の差分を全件列挙**する。差分 0 のときだけ
  「verdict 保存」。Deny 側への差分は厳格化として列挙、Allow 側への差分は緩和として**批准待ち**（D-Q4）。corpus は書込み保護された場所に置く（S3-O2）。
- RED: ①意図的に 1 件 verdict を変える fixture が差分 1 として出る ②corpus が読めない → `Undetermined`（pass にしない） ③corpus が 0 件 → pass ではなく
  `Undetermined`（空集合は検査対象なし = 合格と読まれる）④再実行で同じ結果（決定論）
  ⑤**command 単位の replay エラー**（片側の blastguard が 1 件の command で panic・タイムアウト・非0 異常終了・出力 parse 不能）→ その command は `Undetermined`。
  「両側とも落ちたから同じ」を `equal` に数えない ⑥**どちらか一方の build 失敗**（統合前または統合後の blastguard が build できない）→ 全体 `Undetermined`（差分 0 にしない）
  ⑦**crash 後に残りの command を打ち切った**場合は、未実行の件数を `Undetermined` として表示（実行できた分だけで pass にしない）。
- fail-closed: `equal` と言えるのは「前後の両側が `Known` な verdict を返し、かつ一致した」command だけ。1 件でも `Undetermined` があれば全体は `Undetermined`。
- 依存: S3-O2 / S3-O4 / **Q7**。

**S7-D4 `consolidation-gate-and-flow`**（依存 D2, D3）
- touched_files: `scripts/check-consolidation-equivalence.py`（新規。置き場は Q15）、`scripts/tests/test_check_consolidation_equivalence.py`（新規）、
  `.githooks/pre-commit`（上記を呼ぶ 1 行。存在確認済み）。flow 側の変更は無い（D2 が起票した item は通常の backlog item として flow が取る。`crates/flow/` を触らない）
- done_criteria: **blastguard の rule / detect パス（`crates/blastguard/src/detect/` と `crates/blastguard/rules/`）に触れる変更は、すべて** D3 が差分 0 を示さない限り commit / merge できない。
  対象は変更されたパスで機械的に決める（**`consolidation` タグは付加情報にすぎず、無くても対象**。タグを外せば逃げられる設計にしない）。
  flow が D2 の item を自動で取る。差分が緩和側なら auto-merge に載せず批准へ送る。
- RED: ①差分ありの変更 → block ②**`consolidation` タグ無しでも** `detect/` か `rules/` を触る変更は同じく検査される（タグの有無で結果が変わらない）
  ③D3 が判定不能（replay エラー・build 失敗・crash を含む） → block ④rule/detect パスに触れない変更は本ゲートの対象外（他ゲートは通常どおり）
  ⑤パス判定が不能（差分が読めない） → block。
- fail-closed: 判定不能は block。skip 機構を恒常迂回に使わない（CLAUDE.md §5）。

**S7 KPI**: family 数（D1）、`allow_permitted()` 不許可率（基準 [I] 489/574。測り直してから比較）、統合 1 件あたりの verdict 差分数（目標 0）、
起票 → merge の件数。**KPI は「S7 が減らすべき数が減ったか」を測る**。減らない統合は S3-O7 の revert 候補に載せる。

---

## S8. 知識獲得（作業ログ・Web・論文から「問題または類題の学習データ」を作り、更新する）

### 位置づけ（ユーザー裁定 2026-12-06）

局所的に観測した問題に学習データが無いとき、**作業ログ**（transcript・`blocks.jsonl`・backlog・condukt run・tdd proof）と、
**Web 検索・論文**（同一または類題）から学習データを作り、**版管理・出典付き**で持ち、更新する仕組みそのものを作る。
`scout-l3-not-a-task-source` 裁定との整合: **外部内容は「局所で観測済みの問題」に紐づく参考データであり、それ単独で task にならない**。
外部の未信頼テキストは隔離し、RED と人間/verifier のゲート無しに規則へ昇格させない。

**矛盾の指摘**: `crates/scout/README.ja.md`（20 行目）は「Web ソース URL のいずれか」を証拠として採用条件に挙げている。これは上記裁定
（Web URL +「この repo に無い」だけの候補は採用しない）と食い違う。S8 は scout を直さず、K3 で「問題キーが局所観測に紐づかない外部取得は拒否」を機械化する。
scout 側の文言の扱いは Q17。

### データ源（パスは 2026-12-06 に `ls` で存在確認）

| 源 | パス | 備考 |
| --- | --- | --- |
| block log | `~/.blastguard/blocks/blocks.jsonl` | S3 と共通 |
| 学習状態 | `~/.blastguard/learned/`（`state.json` / `table.json` / `promotions.jsonl` / `status.json`）、`~/.blastguard/approvals/`（`approved` / `pending`） | S6 の出力 |
| done backlog | `<repo>/.backlog/tasks.done.toml` | S3 と共通 |
| transcripts | `~/.claude/projects/-Users-yuki-src-harness/` | S3 と共通 |
| condukt run | `~/.condukt/state` | run 記録 |
| tdd proof | `~/.tdd/state` | S3 と共通 |
| 外部（Web・論文） | 取得時に記録する URL | **未信頼**。保存先は新規の知識 store（Q14） |

### 設計

- **問題キー**: 知識 entry は必ず局所の観測（block の shape key・backlog id・RED test・測定値）を `problem_key` として持つ。無いものは保存しない。
- **entry**（フィールドは提案）: `problem_key`、`source_kind`（`log` / `web` / `paper`）、`source`（パスまたは URL）、`retrieved_at`、`content_hash`、`trust`
  （外部は常に `untrusted`）、`version`、`supersedes`、`refresh_after`。本文は**データ**として境界マーカーで囲んで保持する
  （`code_context` と同じ `--- UNTRUSTED ... ---` 形式。worker 側の既存取り扱い規則を流用）。
- **prompt-injection 対策**: 外部由来のテキストは store に入れる前に `scripts/check-prompt-injection.py` の慣習（隠蔽・検証回避・外部送出にあたる句を検出し、
  `file:line` と該当行を逐語で出し、hit があれば exit 1。`DEFENSE_MARKERS` による防御文脈の判定）で走査し、hit したものは**隔離（active にしない）**して報告する。
  現在の `TARGET_GLOBS` は repo 内の prompt asset 限定なので、store を走査するには入力パス指定の拡張が要る（K3）。走査を通っても**指示としては従わない**（データとして読む）。
- **昇格**: 知識 entry は規則・prose・gate に直接ならない。規則化は S3-O5 の proposal pipeline（RED + 独立 verifier）と S3-O6（人間批准）を通る。
  LLM の要約は derived と印を付け、原文の hash と対にする。
- **更新**: `refresh_after` を過ぎた entry は再取得し、版を上げ、`supersedes` で旧版を残す。再取得に失敗した entry は**削除も fresh 扱いもせず stale と明示**する。

### phase

**S8-K1 `knowledge-store-schema`**
- touched_files: `crates/harness-core/src/knowledge/`（新規。置き場は Q14）、`crates/harness-core/src/lib.rs`、`crates/harness-core/tests/knowledge_store.rs`（新規）
- done_criteria: 上記 entry の型と append-only な版管理。`problem_key` 無し、`source` 無し、`trust` 無しの書き込みを型で拒否。
- RED: ①`problem_key` 空 → 書けない ②外部 entry で `trust != untrusted` → 書けない ③同一 `content_hash` の再書き込みは版を増やさない ④store が読めない → `Undetermined`。
- fail-closed: 読み取り不能を「知識なし」と読ませない。

**S8-K2 `log-dataset-builder`**（依存 K1、S3-O1 の reader）
- touched_files: `crates/harness-core/src/knowledge/log_builder.rs`（新規）、tests
- done_criteria: 問題キーを受け、上表の局所データ源から該当 record を決定論的に抽出して entry 化する（LLM は要約のみ）。読めない源は `Undetermined`、
  「該当無し」は全源が `Known` のときだけ。
- RED: ①壊れ行は件数表示 ②1 源が読めない → 結論 `Undetermined` ③同じ入力で同じ出力。

**S8-K3 `external-fetch-quarantine`**（依存 K1。**S8 で最も慎重に扱う phase**）
- touched_files: `crates/harness-core/src/knowledge/external.rs`（新規）、`scripts/check-prompt-injection.py`（store 走査用の入力パス指定を追加）、
  `scripts/tests/test_check_prompt_injection.py`（既存の有無を実装時に確認）
- done_criteria: Web / 論文の取得結果は、`problem_key` が局所観測に解決できる場合だけ保存する。保存前に injection 走査し、hit は隔離。
  取得結果は常に `untrusted`、境界マーカー付きで保持し、実行・source・shell 展開の対象にしない。
- RED: ①`problem_key` が局所観測に無い（Web URL +「この repo に無い」だけ） → 保存拒否 ②隠蔽を促す句を含む取得物 → 隔離され exit 非0、`file:line` と逐語行が出る
  ③走査器が落ちた → 保存せず `Undetermined`（clean 扱いにしない） ④取得失敗 → 既存 entry を stale と印し、削除も fresh もしない。
- fail-closed: 走査不能・解決不能は保存しない側。**外部サービスを判定の権限者にしない**（CLAUDE.md §7: 外部は参考意見まで）。取得に使うツール・host の制限は Q14。

**S8-K4 `refresh-schedule`**（依存 K2, K3。ブロッカー: Q18 の間隔）
- touched_files: `daily` の登録タスク（S2-T8 と同じ local 機構）の設定、`crates/harness-core/src/knowledge/refresh.rs`（新規）、tests
- done_criteria: `refresh_after` 超過 entry を再取得または再構築し、版を上げる。間隔は設定値で、**既定値を本書では決めない**（Q18）。
- RED: ①期限内は再取得しない ②期限超過で版が増え `supersedes` が残る ③再取得失敗で stale
  ④**設定が不正または判定不能**（間隔が未設定・parse 不能・範囲外）→ 対象 entry を **stale と印し、非0 で終了し、取得は行わない**（取得 0 件で成功に見せない。設定が決まらないまま外部へ fetch しない）。

**S8-K5 `knowledge-consumers`**（依存 K1。K3 無しでも log 由来の entry だけで先行可）
- touched_files: `crates/condukt/src/main.rs` の `knowledge` 経路（worker に渡す `knowledge_context` への出力。既存の取り扱いを実装時に確認）、tests
- done_criteria: S7-D2 の起票 item と S3-O5 の proposal が、関連 entry を出典付きで参照できる。外部 entry は `knowledge_context` に常に untrusted 境界つきで出る。
- RED: ①外部 entry が境界マーカー無しで出力されない ②stale entry は stale と表示 ③entry 0 件は「知識なし」と明示（空で黙らせない）。

**S8 KPI**: entry 数（`source_kind` 別）、stale 率（K4 未稼働の期間は `unmeasured`）、隔離件数、
外部 entry が規則化に寄与した件数（S3-O5 の proposal が引用したもの。0 と `unmeasured` を区別）、`problem_key` 解決不能による保存拒否件数。

---

## 裁定済み事項（ユーザー裁定 2026-12-06。以後の phase に符号化済み）

- **Ask 学習ループ復旧**（memory `ruling-20261206-ask-learning-restore`）: relay 再実行は main 対話で本物の Ask、yes は即学習、batch review は provenance=manual。
  subagent / driver / headless は Deny のまま。undetermined はそのままでは学習しない。→ S6-1〜S6-3。
- **ルール統合 optimizer** と **知識獲得**（同 memory）: 統合は verdict 保存を replay で機械検査、外部知識は問題キー付き・untrusted・RED と批准無しに規則化しない。→ S7、S8。
- **plugin 整理と AI Optimizer の位置づけ**（ユーザー裁定 2026-12-06。旧 memory `ruling-20261206-ai-optimizer` から移管 — 2026-12-13）:
  - plugin prune（30 日の利用測定、rev `9b03a5799`）: 次の 11 個を削除 — session-master、benchkit、ship、daily-report、fetchguard、
    jev、refactor、deepwiki、harness-status、playbook、runbook。
  - evalkit・curate・replaykit・tracekit・trajectoryeval は**削除しない**: AI Optimizer の評価基盤（未配線のため未使用に見える）
    で、そこへ統合する（→ S3-O、上の touched_files 参照）。
  - AI Optimizer（効率・精度・速度の計測、プロンプト書き換え、継続的改善）は、進行中の run と prune が終わった後に
    `docs/DESIGN-ai-optimizer.md` を先に書く（指標・eval set・generator≠scorer・人間が批准する採用）。
  - **利用テレメトリ**（ユーザー依頼 2026-12-06）: plugin / hook / CLI サブコマンド / skill の利用頻度を測る。optimizer 設計の
    Phase 0 として harness-core の共通入口（`run_guarded` / `run_hook` / CLI）から `~/.harness/usage/` へ記録（コマンド・
    プロンプトの本文は記録しない）、skill は gauge の PostToolUse(Skill) hook、報告は `gauge usage`。**「記録なし」は 0 ではなく
    `unmeasured` と表示**し、記録の失敗は verdict を変えないが数えて表示する。→ S1。
  - **自己改善ループ**（ユーザー依頼 2026-12-06）: テスト・実行・作業の記録と memory の追加を読み、plugin 実装自体を改善する。
    memory / CLAUDE.md を最適化し、prose の比重を code / hook へ移し、context 肥大の失敗を避け続け、既存手法（self-evolving
    agents 等）を調査する。optimizer と同じ設計書で、調査の後に設計する。
  - **後続の裁定（同日）**: 各項目（利用テレメトリ、AI optimizer、テスト戦略 + 冗長実行ゲート、自己改善ループ、fugu 計測）に
    実現可能な spec を**それぞれ**書き、別の承認ラウンドを待たずに spec から実装する。**最終ゴール: harness 自身の開発が
    自律になる。**
  - run A（cvewatch→hostaudit、`run-20261206-005850-70251`）完了時は main を push し `scripts/rollout-plugins.sh` を実行する
    （同日のユーザー指示。一回限りの指示で、現在は効力を持たない）。
- **fugu-router ↔ backlog 連携**（memory `ruling-20261206-fugu-backlog-linkage`）: 出荷後に不明な連携は `unlinked`、推測で結ばない。**出荷前の過去記録は `undefined` のまま、backfill しない**。→ S5 拡張。
- **プロセスゲートは作業を止めない**（memory `ruling-20261206-process-gates-dont-stop`）: tdd / testscope / condukt の 4 つの拒否を自動解決に変更
  （うち「mid-run に main を task worktree へ merge」は 2026-11-08 / 11-14 の「run は最後に 1 回だけ統合」裁定を**撤回**）。
  本書の S6〜S8 の phase は、各 task worktree で main の取り込みを行ってよい前提で書く（本書の既存記述に旧裁定を引くものがあれば別途直す）。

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
- **Q13**（S6-3）学習器が「decline と読んではいけない自バイナリ」の集合の定義（どのファイル・どの規則で決めるか）。**ブロッカー: S6-3**。
  **【決定済み 2026-12-06】** ユーザー回答: 「S6-3 "own binaries" = ~/.claude/plugins/cache/yukineko/**/bin + committed repo scripts/ (same scope as driver Allow rulings)」。
  出典: memory `ruling-20261206-ask-learning-restore.md` の「Answers 2026-12-06」。S6-3 のブロッカーは解消。
- **Q14**（S8）知識 store の置き場（`~/.harness/knowledge/` 案は未決。`~/.harness` 自体は存在確認済み）と、外部取得に使うツール・host の制限（allowlist を持つか）。
  **ブロッカー: S8-K1、S8-K3**。
- **Q15**（S7）検出器・equivalence ゲートの置き場（`scripts/` の python 案か、Rust crate か。blastguard は command safety のみなので blastguard 内には置かない前提）。**ブロッカー: S7-D1、S7-D4**。
- **Q16**（S6-1）FINAL OVERLAY（ユーザー裁定 2026-12-04「permission の Ask を根絶」）に対する例外を、relay 再実行の main 対話に限る点は 2026-12-06 の裁定に従う。
  ただし **flow driver 配下の main**（driver は Ask を出さない裁定 2026-11-21）で relay 再実行が起きたときの扱いは本書で決めていない（S6-1 の RED ④は Deny 固定）。
  **【決定済み 2026-12-06】** ユーザー回答: 「flow-driver main session: relayed re-run stays Deny, recorded, and listed in S6-2 batch review」。
  すなわち RED ④の Deny 固定を維持し、記録し、S6-2 の batch review に載せる。出典: memory `ruling-20261206-ask-learning-restore.md`「Answers 2026-12-06」。
- **Q17**（S8）`crates/scout/README.ja.md` の「Web ソース URL を証拠にできる」記述と `scout-l3-not-a-task-source` 裁定の食い違いの解消方法（文言修正か、scout 側の機械化か）。
- **Q18**（S8-K4）知識の再取得間隔（**既定値を置かない**。測定後に人間が決める）。**ブロッカー: S8-K4**。
- **Q19**（S5X-F4）「近い規模の item」の比較軸（touched_files 数か diff 行数か）と `insufficient-sample` の最小標本数。**ブロッカー: S5X-F4 の比較列**。
- **Q20**（S6-4）[I] の 684 / 574 / 489 を再現する測定コマンドが memory に無い。S6-4 で測り直して本書に追記するまで、これらは基準線として**未検証**。
- **Q22**（S6-1）同一 session の subagent が、system harm ではないが有害な command を自分で relay queue に積み、main に Ask を出させ、yes が shape 全体に対して学習される。
  これは許容するか、relay 由来の Ask からの学習に N>1 の承認を要求するか、特定の class を除外するか。**本書では決めない**（S6-1 の (b)〜(d) は偽造・他 session・近似一致を塞ぐが、
  正規の subagent 自身が積む行は塞がない）。
  **【決定済み 2026-12-06】** ユーザー回答: 「relay-originated prompts are NOT learner input (human still decides execution); learning only from direct Asks + S6-2 batch review」。
  すなわち relay 由来の Ask は学習器の入力にしない（実行の可否は人間が決める）。学習は直接の Ask と S6-2 の batch review からのみ。出典: memory `ruling-20261206-ask-learning-restore.md`「Answers 2026-12-06」。
- **Q23**（S6-2 と S6-1 (d)）**共通の信頼の根**: ①S6-2 は transcript の `AskUserQuestion` tool_result を「人間の回答の証跡」にし、②S6-1 の条件 (d)
  `relay::provenance == Verified` は `crates/harness-core/src/relay.rs` 84-87 行付近の定義（行の `session_id` が file の session と一致し、
  かつ `<transcript stem>/subagents/agent-<agent_id>.jsonl` が**存在する**）に依存する。どちらも「agent が `~/.claude/projects/` 配下へ書けない」ことが前提で、
  書ければ偽造 transcript・偽造 subagent transcript ファイルで Verified / 人間の回答を作れる。
  **検証者の探索結果（本書は再実行していない。下の行番号は 2026-12-06 に本ツリーで見えた位置）**: `crates/blastguard/src/exclude.rs` の 13-14 行・27〜28 行・
  `inside_claude_state_tree`（747 行付近。712〜750 行の範囲）は `.claude/projects/` を「**除外（exempt）を取り上げる**」だけの規則で、**削除側のみ**に効く
  （doc コメントに「a Write with content stays Allow」とある）。`crates/blastguard/rules/*.toml` に transcript / projects を扱う行は `grep -il 'transcript\|projects'` で 0 件。
  **blastguard を実際の書込みに対して走らせたことはない**ので、汎用規則がそのような書込みを止めるかは**未観測**（止める・止めないのどちらとも言えない）。
  保護が無い、または観測できないなら、証跡・provenance の置き場を別に決める必要がある。**ブロッカー: S6-2、S6-1 の (d) と RED ⑪**。
  **【決定済み 2026-12-06】** ユーザー回答: 「BOTH — blastguard Deny for Bash/Write/Edit writes under ~/.claude/projects/ (RED first) AND proof from a hook-only answer log (itself write-protected). Unblocks S6-1(d)/S6-2 once both land.」
  出典: memory `ruling-20261206-ask-learning-restore.md`「Answers 2026-12-06」。実装順は RED が先: blastguard の `~/.claude/projects/` 書込み Deny の RED は
  `crates/blastguard/tests/transcript_write_deny_20261206.rs`（HEAD で 5 件が RED、読み取り・他の `~/.claude` 配下の書込みは Allow の対照）。
  hook-only answer log（自身も書込み保護）は別タスク。**両方が入るまで S6-1 (d) と S6-2 のブロックは解除されない**。
- **Q21**（S5X-F1）flow → condukt の backlog id 運搬の実装先（flow 側か condukt 側か）。grep では既存経路が見つからなかった。**ブロッカー: S5X-F1**。
