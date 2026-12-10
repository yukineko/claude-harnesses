# DESIGN — client-delivery（SES 人月置換に向けた fde 拡充・自律進化・顧客環境セキュリティ）

作成: 2026-12-10。状態: 計画（未着手）。

## 目的

人月（SES）で提供されている開発・テスト・保守を、AI エージェント＋harness で置き換えて納品できるようにする。
顧客が人月に払っている価値（要件の吸収・実装・品質保証・納品物と説明責任・顧客環境での安全）を、
**機械判定と証跡**で代替する。Claude Code 本体が将来吸収しうる機能も、今必要なら作る（あとで不要になるのは許容。ユーザー裁定 2026-12-10）。

## ユーザー裁定（2026-12-10）

| # | 論点 | 裁定 |
|---|---|---|
| R1 | blastguard の使命（system / main を壊さない、2026-12-08）と顧客環境のセキュリティ要件の両立 | **顧客プロファイルで追加**。自分の環境は現使命のまま。fde で登録した顧客案件の root 配下だけ、プロファイルで Deny カテゴリ（秘密情報・通信先・本番破壊・依存導入）を追加で有効化する |
| R2 | usage ログに判定結果を記録しない（2026-12-07 裁定） | **変更: 判定結果（allow/deny/block）も記録する**。採掘器の主入力にする |
| R3 | ログから自動生成したルールの自動化範囲 | **shadow（観測のみ）まで自動**。block への昇格は人間が批准。緩和方向はすべて人間の批准が必須 |
| R4 | 「顧客」の単位 | **顧客 = ユーザ**として扱う。guard は**ユーザごと・repo ごと**に必要（R1 の「顧客プロファイル」は fde 登録 root 限定ではなく、ユーザ×repo のスコープで適用する） |

### スコープモデル（R1 + R4）

判定のスコープは `(user, repo)` の 2 階層。プロファイルは次の順に**重ねる**:

1. **baseline** — 現行 blastguard の使命（system / main を壊さない）。全スコープ共通。
2. **user プロファイル** — そのユーザ（顧客）に共通の追加 Deny（秘密情報・通信先・本番破壊・依存導入など）。
3. **repo プロファイル** — その repo 固有の追加 Deny・許可ドメイン等。

不変条件:
- 下の層は**締める方向にしか**上の層を変えられない（repo プロファイルで user の Deny を外せない）。緩和は人間の批准を経た明示的な例外記録のみ（R3 と同じ非対称）。
- スコープの解決不能（user が決まらない・repo root が決まらない・プロファイルが読めない／パース不能）は **Deny 側**（§3）。
- ログ・学習結果・監査ログ・fde state は `(user, repo)` で分離し、user をまたいで共有しない。
- user の識別方法（OS ユーザ / 明示設定ファイル / Claude アカウント）は F1 の設計時に決める（要ユーザー判断）。

## 現状（2026-12-10 の調査 subagent 3 体の報告。コード位置は報告時点）

- **fde 0.1.58**: 5 段（把握→批准→RED→fix→報告）は完成度が高い。不足 = 顧客テキストからの要件取り込み / 顧客向け質問リスト / 変更要求・反復（begin で批准が消える）/ 回帰ベースライン / 納品文書生成 / 案件単位の分離 / Rust 以外の sandbox プロファイル / 未批准 target がある間の無関係な Bash の誤 deny。
- **セキュリティ**: 破壊防止（ホスト・main）は強い。空白 = 秘密情報の持ち出し（Read/Grep は hook 対象外、egress ルールは mission KEEP に無く全 Allow）/ 通信先 allowlist なし / 全操作の監査ログなし / 顧客ごとのポリシー・ログ分離なし / 依存導入の制御なし / 顧客本番の破壊コマンド（kubectl・terraform・aws・psql）は Allow / prompt injection 走査は WebFetch のみ。
  - **観測済みバグ**: fetchguard が WebSearch の tool_response 形状を認識できず、毎回 "unrecognised tool_response shape" を出す（本セッションで全 WebSearch 呼び出しで観測）。検索結果本文は一度も走査されていない。
- **自律進化**: 実装済み = usage writer（S1-U1/U2、invoked/panic のみ）、optimizer ledger reader（S3-O1、本番呼び出しなし）、Ask 学習（S6 旧ループ、使命フィルタ後は入力が枯渇）、fugu-router の merge churn（モデル選択用のみ）、gate_outcomes / disposition（表示のみ）。未実装 = 採掘器（O3）・提案→shadow→昇格（O4/O5）・緩和/厳格化の分類（O6）・効果追跡（O7）・ゲート単位の見逃し帰属。

## 実施項目

依存の基盤 → 価値の大きい順。各項目は **RED テストを独立 agent が書き、RED を観測してから実装**（CLAUDE.md §2）。
backlog への起票は RED テストを伴って行う（`backlog add --repro-test`）。

### 波 0 — 観測済みバグ

- **B0** fetchguard: WebSearch の tool_response 形状（results 配列等）を走査対象に含める。形状不明は今どおり fail-closed 警告。

### 波 1 — 基盤（案件の名前空間・判定ログ）

- **F1** スコープ解決: 各 hook 呼び出しで `(user, repo)` を決定論的に解決する共通部品（harness-core）。state・evidence・ログ・ポリシーの置き場をこれで分ける。ユーザ A の学習・ログがユーザ B に流れない（R1・R4・C 系の前提）。
- **C1** usage ログに verdict（allow / deny / block / ask、gate 名、rule id）を記録（R2）。harness-core の共通入口で入れる。
- **B1** プロファイル層（R1・R4）: baseline → user → repo の 3 層を重ねる追加 Deny カテゴリの枠組み。締める方向のみ合成可能。読み込み不能・パース不能は Deny（§3）。

### 波 2 — 顧客環境セキュリティ（B1 の上に載せる）

- **B2** 秘密情報: Read/Grep/Glob も hook 対象にし、`~/.ssh`・`.env`・credentials 類の読み取り、ネットワーク系コマンドへの環境変数・秘密ファイルの受け渡しを Deny。
- **B3** egress allowlist: 案件ごとの許可ドメイン以外への curl/wget/git remote 等を Deny。
- **B4** 本番破壊: kubectl delete/apply、terraform apply/destroy、aws/gcloud の変更系、DB クライアントの DDL/DML を Deny（読み取り系は Allow）。
- **B5** 依存導入: npm/pip/cargo/gem 等の install を、lockfile 準拠以外 Deny（または案件ごとの許可リスト）。
- **B6** 監査ログ: 案件単位の append-only・hash chain の操作ログ（全ツール呼び出しと判定）。顧客に提出できる形式で export。
- **B7** prompt injection: fetchguard の走査対象を、顧客 repo の Read 結果・Bash 出力・MCP（チケット等）出力へ拡張（advisory。顧客案件では警告を監査ログにも残す）。
- 既存 p1: 8cb24a67 / 9fc69d02 / 225d0cdf（blastguard の既知の穴）は本計画と独立に進める。

### 波 3 — fde 拡充（納品ワークフロー化）

- **A1** 顧客テキストからの要件取り込み: チケット・議事録・メールを入力に、受け入れ基準候補を**顧客文書の逐語引用付き**で生成。曖昧点は推測で埋めず質問リストとして出力（顧客に送れる形式）。
- **A2** 変更要求・反復: spec の版管理。要件ごとの fingerprint を持ち、変更のない要件の evidence は再批准後も有効。差分要件だけ RED→GREEN をやり直す。
- **A3** 回帰ベースライン: 批准時に既存テストスイートの結果を記録し、GREEN 後に比較。既存挙動の退行は report を非 0 にする。
- **A4** 納品物生成 `fde deliver`: テスト仕様書・試験成績書・トレーサビリティ表（要件↔テスト↔commit↔結果）を Markdown/CSV で出力。全記載を evidence id に紐づけ、紐づかない記述は出さない（§4）。
- **A5** sandbox プロファイル: node / python / java 等のキャッシュ・ツールチェーンを evidence CMD の閉じ込めで使えるようにする。
- **A6** gate 摩擦: 未批准 target がある間でも、target root に触れないと解決できる Bash は止めない（解決不能は今どおり deny）。
- **A7** 納品経路: 顧客 repo への納品ブランチ／PR の作成手順を SKILL に定義。

### 波 4 — 自律進化（C1 の上に載せる）

- **C2** 採掘器（S3-O3）: verdict ログ＋既存ログ（blocks.jsonl・donegate log・merge churn・gate_outcomes）から、誤検知候補（block → 人間の上書き）と見逃し候補（gate 通過 → fix/revert）を**ゲート・ルール単位に帰属**して抽出。
- **C3** 提案→shadow（R3）: 見逃し候補から新ルール／テスト案を生成し、shadow（観測のみ）で自動追加。当たり・外れを実測して提案に添付。block への昇格は人間の批准。緩和（誤検知の解消）も人間の批准。
- **C4** 効果追跡（S3-O7）: 昇格後のルールの誤検知率・見逃し率を追跡し、悪化を検出したら提案（自動 revert はしない。R3 の範囲外のため）。
- **C5** S6 の再定義: 使命フィルタで入力が枯れた Ask 学習を、プロファイル層（B1）下の Deny/Ask の学習に付け替えるか撤去するかを決める（要ユーザー判断）。
- **C6** 顧客案件のログも採掘対象にする。ただし `(user, repo)` スコープを越えて学習を共有しない。

## 完了の定義

- 各項目: 独立 agent が書いた RED テストが RED→GREEN（`backlog done --test --red-rev`）。
- 計画全体: 模擬顧客案件 1 件を A1→A4 まで通し、user / repo プロファイル（B1〜B6）下で実行し、監査ログと納品物が出力されること。人間の介入回数を記録する（経済性の初回測定）。
