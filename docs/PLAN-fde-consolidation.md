# PLAN — fde を中心にした再編（裁定 S5）

作成: 2026-12-11。状態: 計画。着手は N6 とプローブ 2（tactio）の完了後（`docs/DESIGN-fde-autonomous-run.md`）。
根拠: 読み取り専用の棚卸し（独立 subagent、2026-12-11）。依存関係は README・hooks・grep によるもので、一般語（backlog・ship 等）は誤検出を含む。

## 位置づけ（57 crate）

| 区分 | crate | 扱い |
|---|---|---|
| 中核 | fde | 開発の流れの主軸（取り込み → 仮定付き spec → 批准機能 → RED → 実装 → GREEN → report → 人間の事後確認） |
| fde が呼ぶ部品 | condukt（実装の委譲）、tdd（RED 先行の強制）、specguard（specforge・監査）、riskgrade（可逆性の判定）、fugu-router（検証者のモデル選択）、overwatch（事後確認の窓口）、propguard・mutategate（偽 GREEN の検出）、reviewgate、schemaguard・progeffect・trajectoryeval、**webqa（web 要件の GREEN 判定へ降格）** | 部品として残す |
| 全工程の安全ゲート | blastguard、fetchguard、modelguard、onepass、budgetguard、parallelguard、stuckguard、session-master、precommit-audit、answerlang、cmdstyle、hostaudit、ship | fde の外側に独立して残す |
| 観測・計測 | interventions、gauge、session-insights、tracekit、replaykit、evalkit、curate、benchkit、difflog、daily-report、harness-status、beacon、context-governor、ctxrot、jev、deepwiki | 残す（D/O 台帳・W-G の元データ） |
| 統合 | **flow・autoflow → fde**（ループ driver と Stop 抑止を fde の完了判定へ） | 統合 |
| 入力として位置づけ直す | backlog（要件キューの実体）、compass・scout（任意の供給源）、hypothesis（W-F の効果測定に限定）、playbook・runbook（判断基準の外在化） | 残す |
| 廃止候補 | **sitecraft**（「設計判断をすべてユーザーに決めさせる」が委任のモデルと逆。dev server 管理と壊れたページの検査だけを fde・webqa に吸収） | 段階的に廃止 |

## 方向: fde は「切り分けて振り分ける」入口になりうる（ユーザー指摘 2026-12-11）

プロジェクト・プロダクトによって、必要な処理とフローが違う。1 本のフローにすべてを押し込めると、どれにも合わない。そこで fde を**入口**にする案をとる。

- **切り分け（triage）**: target と依頼を読み、案件の型を判定する。判定は仮定として記録し、批准機能に含める。判定できない場合は制限側に倒し、把握の工程から入る。
- **振り分け**: 型ごとのフロー（flow profile）を選ぶ。現時点で観測・指摘されている型は次のとおり。
  - 既存・決定文書あり（例: tactio）: 取り込み → 仮定付き spec → 批准 → RED → GREEN
  - 新規（N8）: 要件の取り込み → スタック選定と雛形を仮定にする → 批准 → 実装
  - 中身が不明な既存・レガシー（N9）: 把握（地図・ビルド手段・特性テスト）→ 以後は既存の型
  - web の画面を伴うもの: GREEN 判定に webqa を使う
  - harness 自身: 自己適用（rollout を実行の途中で行わない、など）
- **共通の部品**: 仮定付き spec、批准機能（敵対的検証 → 総合判断 → 必要なら Ask）、証跡（正本は fde の台帳 — D1）、report と人間の事後確認、安全ゲート。どのフローもこれらを組み合わせて作る。
- この方向は、再編の段 3（flow・autoflow の統合）の**設計の前提**にする。型の一覧は固定せず、プローブで新しい型が見つかったら足す。

## 決めたこと（S3: 可逆な設計判断として決定。事後確認の対象）

- **D1 台帳の正本**: 証跡の正本は **fde の evidence ledger** とする。tdd は「RED 先行」と「テスト担当と実装担当の分離」を強制する**エンジン**として残し、fde から呼ぶ。理由は、fde が中心だから。二重台帳の解消（tdd の記録を fde へ寄せるか、参照だけにするか）は再編の段 3 で行う。

## 再編で守る不変条件（壊したらテストで示せるまで廃止しない）

1. 批准前は target を編集できない（fde gate）。flow を統合しても回避経路を作らない。
2. Stop 抑止：未完了で終われない（autoflow・reviewgate の fail-closed）。
3. 止まらない契約（flow）：人間に問わずに進む。
4. RED が先：tdd の分離と F→P オラクル。
5. finder と verifier の分離：onepass・modelguard と、批准機能の多段検証を両立させる（衝突は要調査）。
6. 可逆性の区分：riskgrade による S4 の判定。
7. sitecraft の廃止で、web 成果物の完成確認（壊れたページ・セキュリティ検査）を空白にしない（webqa へ）。
8. 委任レベルを上げるのは人間だけ。

## 順序

1. 準備: sitecraft の利用実績を確認する（interventions 等）。onepass と批准機能の衝突を確かめる。
2. sitecraft を降格する（webqa を fde の部品として明記し、sitecraft は廃止を告知）。
3. flow・autoflow を fde に統合する（backlog の claim を fde の入口に、Stop 抑止を `fde report` の完了判定に）。あわせて D1 の台帳を一本化する。
4. 供給源を整理する（compass・scout・hypothesis・backlog を fde の入力に）。
5. 批准機能を事後確認の窓口（overwatch）と D/O 台帳（interventions）に接続する。

各段は fde 自身で回す（DESIGN「確認対象と自己適用」）。
