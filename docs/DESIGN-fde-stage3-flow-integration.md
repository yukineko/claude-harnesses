# DESIGN — 再編 段 3: flow・autoflow を fde に統合する

作成: 2026-12-13。上位: `docs/PLAN-fde-consolidation.md`（順序 3）。ユーザー指示 2026-12-13「やって」。
ゴールは人間が決めた（PLAN）。以下の詳細は AI の判断（D-n）であり、事後確認の対象。

## D1 の意味
fde の evidence ledger を唯一の正本にする（PLAN:34）。tdd は fde が参照するエンジンとして残し、`.tdd` を
第 2 の台帳にしない（piece 10・11）。

## 現状の振る舞い（棚卸し）
| # | 振る舞い | 場所 |
|---|---|---|
| F1 | Stop `flow stop-gate`: 登録済み driver が仕事を残す間 block。他 run の claim は除外、circuit trip は可視 allow | `crates/flow/src/stop_gate.rs`, `decide.rs`, `probes.rs` |
| F2 | 判定不能は "UNCHECKED" 付きの可視 allow（2026-12-08 裁定。SKILL.md の「まず 1 回 block」は古い） | `decide.rs:322-345` |
| F3 | `flow-watch`（Monitor 用監視） | `crates/flow/bin/flow-watch` |
| F4 | `/flow` skill のループ手順 | `crates/flow/skills/flow/SKILL.md` |
| A1 | Stop `autoflow stop`: 自 session の condukt run に pending があれば block、進捗ベースで継続 | `crates/autoflow/src/main.rs`, `condukt.rs`, `state.rs` |
| A2 | 他の live driver がいれば黙って退く | `main.rs:202-227`, `lock.rs` |
| A3 | 明示的なユーザー停止は 1 回 allow | `stop_intent.rs` |
| A4 | 判定不能は 1 回 block → allow | `main.rs:191,216,502` |
| A5 | delegation-audit（fugu-router record 無しで 1 回 block） | `delegation_audit.rs` |
| A6 | PreCompact: resume marker | `main.rs:601,643` |
| A7 | UserPromptSubmit: `/flow` は bypassPermissions 以外 block、compact 後に 1 回再開注入 | `main.rs:632,688`, `flow_bypass.rs` |
| A8 | 設定 `~/.autoflow/config.toml`・`AUTOFLOW_DISABLE=1` | `config.rs` |

## 統合後の配置
- F1/A1/A2/A4/A5 → **`fde stop-gate`**（Stop hook 1 本）。述語 P-report（新規: この session が所有する target は
  `fde report` と同じ関数で 0 であること）・P-driver（F1 を移植）・P-condukt（A1/A2/A4/A5 を移植）。
  どれかが block なら block。block が無く判定不能があれば、その述語の現行の扱い（F2 は可視 allow、A4 は 1 回 block、
  P-report は §3 に従い 1 回 block）。
- F3 → `crates/fde/bin/flow-watch`（名前は維持）。F4 → `crates/fde/skills/loop/SKILL.md`（`/fde:loop`）。
- A3 → fde（P-report と P-condukt に適用）。A6/A7 → `fde pre-compact` / `fde prompt-submit`（`/fde:loop` も対象）。
- 互換: fde 側を rollout して確かめるまで flow・autoflow の hook は残す（二重 block は制限側なので安全）。
  その後 flow は skill だけの shim（`/flow` → `/fde:loop`）、autoflow は削除。shim は段 4 の終わりに外す。

## piece（merge 順）
各 piece は RED テスト（テスト担当 agent）→ 実装（別 agent）→ merge。fde は piece 1 から `--canary` で rollout。

| # | 内容 | 依存 | 規模 | 状態 |
|---|---|---|---|---|
| 1 | `fde stop-gate` + P-report | — | M | 済 |
| 2 | 人間の批准待ちは block しない（systemMessage） | 1 | S | 済 |
| 3 | 明示停止（A3） | 1 | S | 済 |
| 4 | P-driver 移植（F1/F2）＋ flow テスト移植 | 1 | M | 済 |
| 5a/5b | P-condukt 移植（A1/A2/A4/A8）＋ autoflow テスト移植 | 1,3 | L | 実装済（fde 0.1.174、`crates/fde/src/p_condukt/`。backlog へ問い合わせるのは継続フェーズのときだけ。condukt run-state の判定不能も A4 と同じ bounded） |
| 6 | delegation audit（A5） | 5 | S | 済。ただし transcript が読めないと発火しない fail-open と、`/fde:loop` では発火しない検出条件（`backlog lock acquire` を要求）を 2026-12-15 に確認。`/fde:loop` は `backlog driver register` だけを使い、委任記録（`fugu-router record --delegation`）も指示しないので、A5 は `/fde:loop` では発火しない（実質無効）。判断（AI・可逆）: コードは変えず、stage 4 の piece 7（loop skill の改修）で A5 を配線するか廃止するかを決める。判定不能時の fail-soft は D-1 の判断のまま（既存テスト `stage3_p6_delegation_audit` が固定）で、これも同じ時に見直す（fde 0.1.184、`crates/fde/src/p_condukt/delegation_audit.rs`。autoflow と同じ順序・`delegation_audit_warned` を `~/.autoflow/state/<session>.json` に永続化。判定不能は autoflow 同様 fail-soft で非発火） |
| 7 | `fde prompt-submit` / `fde pre-compact`（A6/A7） | — | S | 済 |
| 8 | `fde intake`（backlog claim → begin） | 1 | M | 済 |
| 9 | `fde intake done`（report 0 のときだけ backlog done） | 8 | S | 済 |
| 10 | D1: 証跡に author、red と green の author 同一を拒否 | — | M | 済 |
| 11 | D1: `--tdd-task` で tdd oracle を参照記録 | 10 | S | 済（fde 0.1.183、`crates/fde/src/evidence/tdd_oracle.rs`） |
| 12 | flow-watch を fde へ移動 | — | S | 済 |
| 13 | `/fde:loop` skill | 4,8,9 | M | 済（fde 0.1.182、`crates/fde/skills/loop/SKILL.md`） |
| 14 | `/flow` を shim に、flow の Stop hook を外す | 4,13 rollout 後 | S | 済（flow 0.2.60 / fde 0.1.189。`/fde:loop` を自己完結化、`/flow` は shim、flow の hooks.json から Stop を除去。flow バイナリと `stop-gate` サブコマンドは残す。merge は fde rollout 後 — D-8） |
| 15 | autoflow を削除 | 5,6,7 rollout 後 | M | 済（fde 0.1.194。`crates/autoflow` と marketplace 項目を削除、scripts の autoflow 参照を fde へ付け替え。`crates/fde/tests/stage3_p15_autoflow_removed.rs`） |

## 判断（D-n）
移植の逸脱（移植しない・挙動を変える）は、受け入れる前に docs/rulings*.md と元のテストで裁定との衝突を確かめる。2026-12-14 に repeat waiver（裁定 2026-09-18）を落として push review で差し戻された（P5-W）。

- D-1 統合 Stop gate。各述語の判定不能時の扱いは現行のまま（F2・A4 はユーザー裁定由来なので変えない）。P-report は §3。
- D-2 P-report が stop を通すのは report=0・人間の批准待ち・明示停止・condukt circuit trip のときだけ。批准待ちで block すると
  デッドロックか批准ゲートの回避を誘う。暴走は stuckguard / budgetguard が抑える。
  批准済み target の `target.toml` が読めない場合も、notice 付きで通す（`fde evidence` がそこで exit 2 になり、block すると
  デッドロックするため）。これは AI の判断（判断・事後確認対象。テストで確かめた事実ではなく、測れないので判断で決めた。
  D レコード / `overwatch review-queue` に載せて事後確認する）。
- D-3 `fde intake` は即 begin する（後回しにすると批准前に編集できる窓が開く。不変条件 1）。
- D-4 `/fde:loop` の起動は、claim したタスクへの begin の許可とみなす（ユーザーが明示起動し、bypass モードが必須）。
- D-5 run id `flow-<S>`・`flow-watch`・`ViolationSource::Autoflow`・`AUTOFLOW_*` の名前は維持（改名は GATE crate に波及）。
- D-6 D1 は「参照のみ」: 完了判定は fde だけ。tdd oracle は fde から呼んで結果を記録。`--tdd-task` は当面任意。
- D-7 タスクの型による振り分けは後回し。すべて既存の fde フローを通す。
- D-8 旧 hook は移植テストが通り fde を rollout した後にだけ外す（S5）。
- D-9 fde は `--canary` で rollout。
- D-10 `/flow` shim は段 4 の終わりまで。
