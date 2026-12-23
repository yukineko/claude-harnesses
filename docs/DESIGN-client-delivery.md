# DESIGN — client-delivery（SES 人月置換に向けた fde 拡充・自律進化・顧客環境セキュリティ）

作成: 2026-12-10。状態: 実施中（2026-12-14。項目ごとの状態は docs/ANALYSIS-goal-gap-20261214.md §1）。

## 目的

人月（SES）で提供されている開発・テスト・保守を、AI エージェント＋harness で置き換えて納品できるようにする。
顧客が人月に払っている価値（要件の吸収・実装・品質保証・納品物と説明責任・顧客環境での安全）を、
**機械判定と証跡**で代替する。Claude Code 本体が将来吸収しうる機能も、今必要なら作る（あとで不要になるのは許容。ユーザー裁定 2026-12-10）。

## 立場（ユーザー表明 2026-12-11）

- **AI のコーディング性能の向上は、人間の仕事の形を変える。少なくともやり方は変わる。** ユーザー自身はすでにコードを書いていない（実体験）。この流れは続く。
- **本計画の立場は、この流れを加速させる側である。** 市場の変化（2027〜28 年に段階的、`docs/client-delivery-evidence-20261211.md`）を待ってから動くのではない。変化を起こす道具を作る。したがって R6 の「順序を急いで組み替える根拠は弱い」は**順序**についての判断であって、**速度**を落とす理由にはしない。
- **全企業ではない。vibe coding の段階に留まる企業もあるが、Agentic Coding と FDE への流れは顕著である**（ユーザー表明 2026-12-11）。もうコードは人が書かない。採用はコーディング担当ではなく、コンサル領域（要件の吸収・批准・成果責任）の拡大に向かうという見立て。
  - vibe coding と Agentic Coding の違いは、コードを人が書かない点ではなく、**判定と責任の仕組み**（仕様・批准・機械判定・権限・証跡）があるかどうか。
  - 支える証拠: FDE 求人の急増、AI ラボ自身のコンサル化（OpenAI による Tomoro 買収と導入会社の設立、Anthropic の企業向け AI サービス会社）、Accenture「人は減らず 1 人あたり売上が増加」、日本の SIer の上流シフト表明（`docs/client-delivery-evidence-20261211.md` §2・§3）。
  - 弱める証拠: FDE は母数が小さく「肩書きを変えたコンサル」との批判がある。日本の新卒採用の維持・拡大がどの職種向けかは未確認。
  - 含意: harness が支える相手はコーダーではなく、**FDE 型の人が少人数で多数の案件を、安全と証跡付きで回す**こと。波 3（fde）と波 2（顧客環境の安全）はこれに直結する。
- 傍証（証跡は薄いと承知のうえで）: 若年層の採用減・中堅の採用増（Stanford「Canaries」: AI 曝露の高い職種で 22〜25 歳が相対 13〜16% 減。Indeed: 2025-05〜2026-05 の求人増の 71% がシニア向け）。日本では企業調査がむしろ新卒採用の維持・拡大を示し、表に出ている変化は育成負担（OJT・レビュー時間の増加、約 8 割）まで（同ファイル §5）。米国の構図はまだ日本の統計に表れていない。

全体戦略（FDE 強化 → SES 置換 → 人間を外せるか）: `docs/STRATEGY-fde-autonomy.md`。

## ユーザー裁定（2026-12-10）

| # | 論点 | 裁定 |
|---|---|---|
| R1 | blastguard の使命（system / main を壊さない、2026-12-08）と顧客環境のセキュリティ要件の両立 | **顧客プロファイルで追加**。自分の環境は現使命のまま。fde で登録した顧客案件の root 配下だけ、プロファイルで Deny カテゴリ（秘密情報・通信先・本番破壊・依存導入）を追加で有効化する |
| R2 | usage ログに判定結果を記録しない（2026-12-07 裁定） | **変更: 判定結果（allow/deny/block）も記録する**。採掘器の主入力にする |
| R3 | ログから自動生成したルールの自動化範囲 | **shadow（観測のみ）まで自動**。block への昇格は人間が批准。緩和方向はすべて人間の批准が必須 |
| R4 | 「顧客」の単位 | **顧客 = ユーザ**として扱う。guard は**ユーザごと・repo ごと**に必要（R1 の「顧客プロファイル」は fde 登録 root 限定ではなく、ユーザ×repo のスコープで適用する） |
| R5 | harness 全体の方向（2026-12-11）。`.compass/charter.md` の北極星は内向き（fail-open を書けなくする＝ゲート自体の正しさ）、本計画は外向き（顧客へ納品できる道具）で、2 つが併存していた | **外向きを主、内向きはその土台**。北極星は「顧客に納品できる道具」へ移す。fail-open 対策・三値 verdict などゲートの正しさは、顧客環境で判定を信用できる根拠として位置づけ直し、独立した目的としては追わない。charter は 2026-12-11 に彫り直し済み（`.compass/charter.md`、旧北極星・旧 DoD は【土台】として全文保持） |
| R6 | 波の順序（2026-12-11、証拠調査 `docs/client-delivery-evidence-20261211.md` を受けて） | **順序は 0→1→2→3→4 のまま**。波 2 は **B4 本番破壊・B2 秘密情報を先頭**にする（事故実例に直接対応）。別枠で **fde の模擬顧客案件 1 件を早期に薄く通し**、人間介入回数を測る（経済性の初回測定を前倒し） |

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
  - 実装（0.2.1614）: B4 と共通の profile 層読み込み（`detect/profile_layer.rs`）で `secrets` が有効なとき、Read/Grep/Glob の秘密パス（`~/.ssh`〈`.pub` 除く〉・`.env`/`.env.*`〈example/sample/template 除く〉・`~/.aws/{credentials,config}`・`~/.config/gcloud`・`~/.kube/config`・`~/.netrc`・`~/.pgpass`・`~/.docker/config.json`・`*.pem`/`*.key`/`id_rsa*`/`id_ed25519*`）と、Bash の reader 系コマンド（cat/grep/cp/base64 等と `<` redirect）による秘密パス読み取り、ネットワーク系（curl/wget/scp/rsync/nc 等）への秘密パス・秘密名の環境変数・`env|printenv` 出力の受け渡しを deny。rule id は `secrets-read` / `secrets-exfil`。
  - 層が Undetermined でも秘密パス/秘密受け渡しに該当した呼び出しだけ deny、層なしは既存挙動のまま。profile は秘密に該当した後にだけ読む（無関係な呼び出しは IO なし）。未対応: `$HOME` 起点の再帰 Grep、一覧外の reader、`ssh -i`、DNS 経路、`env; curl` の別セグメントは過剰 deny。
- **B3** egress allowlist: 案件ごとの許可ドメイン以外への curl/wget/git remote 等を Deny。
  - 実装（0.2.1967 / harness-core 0.2.200）: profile 層に `[egress] allow = ["github.com", "*.example.com"]` を追加（`harness_core::profile`、`allow` キー無しの `[egress]` や型違いは Undetermined）。複数層で設定された場合は**積集合**（各層のリストすべてに合致するホストだけ許可。repo 層は baseline を広げられない）。設定済みで空 `allow = []` は全ホスト deny。`deny = ["egress"]` はどれか 1 層にあれば**全ネットワークコマンド deny**（名前付き remote 含む）で、他層の allow に勝つ（tighten-only）。curl/wget/http/https/nc/ncat/netcat/ssh/scp/rsync、URL 明示の `git clone|fetch|pull|push|ls-remote`、`git remote add|set-url` が allow 外ホストへ向かうと deny、rule id は `egress`（`detect/egress_allow.rs`）。ホストは大小無視・port/userinfo 除去、`*.example.com` はサブドメインのみ（apex・`evilexample.com`・`github.com.evil.test` は不一致）。ホストを確定できないもの（`$VAR`・`$(..)`・バッククォート・宛先なし・IPv6・`curl -K`/`wget -i`）は deny。名前付き remote（`git push origin`）は URL を読めないので allow リスト下では通す（判断・未検証）。
  - 層が Undetermined のときはネットワークコマンドだけ deny（B4 と同じ）。profile が無ければ既存挙動のまま。旧 `b2_secrets` の「壊れた層で curl は無関係」の pin は本裁定で置換（例を非ネットワークコマンドへ変更）。
- **B4** 本番破壊: kubectl delete/apply、terraform apply/destroy、aws/gcloud の変更系、DB クライアントの DDL/DML を Deny（読み取り系は Allow）。
  - 実装（0.2.1611）: profile 層（`<HOME>/.config/harness/profile/{baseline,user}.toml` と `scoped_dir(<HOME>/.config/harness/profile/repos, scope)/profile.toml`）の合成で `prod_destructive` が有効なとき、kubectl/helm/terraform/aws/gcloud/psql/mysql/mongosh は**読み取り系の列挙以外をすべて deny**（未知サブコマンドも deny）。rule id は `prod-destructive`。
  - 層が Undetermined（壊れた TOML・未知キー・HOME/scope 解決不能）のときは、これら 8 プログラムに**該当するコマンドだけ** deny（それ以外は不変）。層ファイルが無ければ既存挙動のまま。
- **B5** 依存導入: npm/pip/cargo/gem 等の install を、lockfile 準拠以外 Deny（または案件ごとの許可リスト）。
  - B5 実装（blastguard 0.2.1969 / harness-core 0.2.202、want 561f189e、ユーザー裁定 2026-12-24「B3 と同じ例外で blastguard に」）: profile 層に `[deps] lockfile_only = true|false`（どの層かが true なら有効・false は緩めない）。有効な案件だけ、`npm install|i|add <pkg>`・裸の `npm install`・`yarn add`・`pnpm add`・`pip install <pkg>`/`-e`・`uv add`・`poetry add`・`cargo add|install`・`gem install`・`bundle add`・`go get` と、package が `$VAR` で決まらない install を rule id `deps` で Deny。`npm ci`・`--frozen-lockfile` の install・`pip install -r FILE`・`cargo build --locked`・`bundle install --frozen`・`go mod download` は通す。層が壊れているときは install 系だけ Deny。詳細と対象外は `docs/specs/blastguard-policy.md` の B5 節。
- **B6** 監査ログ: 案件単位の append-only・hash chain の操作ログ（全ツール呼び出しと判定）。顧客に提出できる形式で export。
  - B6 実装（harness-core 0.2.201 / overwatch 0.2.151、want a14a2095）: `harness_core::audit`。案件（user,repo scope）ごとに `<HARNESS_AUDIT_DIR || ~/.harness/audit>/<user>/<repo>/audit.jsonl` へ 1 行 `{seq,prev,hash,ts,tool,gate,outcome,rule,session}`。`prev` は直前行の exact bytes（改行除く）の sha256、`hash` は `hash` を除いた行本文の compact JSON の sha256、`session` は `usage_log::session_hash`（生 id は書かない）。C1 共通入口 `usage_log::record_gate_verdict` が verdict ごとに追記する（`tool` は payload の tool_name、無ければ gate 名）。追記は flock 下で「最終行読み＋追記」を行い、lock 不能・最終行不能は Err で何も書かない（seq を推測しない）。追記失敗は verdict を変えないが、stderr と `<usage dir>/audit-failures` に残す（黙らない）。`overwatch audit verify|export`（0 intact / 1 broken / 2 undetermined / 3 intact だが append 失敗の記録あり）で検証・顧客提出用 export（want c7db6dae: live が `HARNESS_AUDIT_MAX_BYTES`〈既定 64 MiB〉を超えると `audit.<n>.jsonl` へ rotate し chain は segment を跨いで続く。verify/export `--dir` は全 segment を 1 chain として扱い、失敗は `<scope dir>/audit-failures` にも残る）。**既知の限界**: 末尾行の削除は chain 単独では検出できない（verify が出す head hash を外部に anchor する）。
- **B7** prompt injection: fetchguard の走査対象を、顧客 repo の Read 結果・Bash 出力・MCP（チケット等）出力へ拡張（advisory。顧客案件では警告を監査ログにも残す）。
  - B7 実装（injectguard 0.1.0、want e645520b、ユーザー裁定 2026-12-24「新しい plugin crate にする」）: fetchguard は 2026-12-16 に撤去済みなので拡張ではなく新 crate `crates/injectguard`。PostToolUse（matcher `Read|Bash|mcp__.*`）で出力を走査し、ヒット時は `additionalContext` に警告（ツール名・untrusted・一致行）を入れ、B6 監査ログへ gate `injectguard` / outcome `warn` で追記する。**ブロックしない・常に exit 0**。パターンと防御文脈の抑制は `scripts/check-prompt-injection.py` から移植（commit 時の Python ゲートはそのまま。`injection_parity_corpus.json` で一致を固定）。parse 不能・`tool_response` 無し・1 MiB 超（先頭 1 MiB のみ走査）・監査追記失敗は沈黙せず警告に明記。既知の限界: 出力が自前で近傍に `untrusted` 等を置くと抑制される（advisory として受容）。詳細は `crates/injectguard/README.ja.md`。
- 既存 p1: 8cb24a67 / 9fc69d02 / 225d0cdf（blastguard の既知の穴）は本計画と独立に進める。

### 波 3 — fde 拡充（納品ワークフロー化）

- **A1** 顧客テキストからの要件取り込み: チケット・議事録・メールを入力に、受け入れ基準候補を**顧客文書の逐語引用付き**で生成。曖昧点は推測で埋めず質問リストとして出力（顧客に送れる形式）。 **実装(DoD-C1、want a3c3f110)**: `fde questions [TARGET] --out DIR` が登録済み spec（批准前でも可）の `[[assumption]]` から `DIR/questions.md` を原子的に書く。`blocking = true` は番号付き質問（statement 逐語・依存する要件 id・任意の `evidence_quote`・`回答: ＿＿＿`）、非 blocking は「前提として置いたもの（確認のみ）」に statement と basis。exit 0 質問なし / 1 blocking あり（ファイルは書く）/ 2 判定不能（何も書かない）。出力に内部パス・session id は出ない。`fde deliver` も同じ形式の `questions.md`（置いた前提と根拠）を書く。測れていないこと: 実顧客の返答を spec に戻す経路（回答の取り込み）は未実装。
- **A2** 変更要求・反復: spec の版管理。要件ごとの fingerprint を持ち、変更のない要件の evidence は再批准後も有効。差分要件だけ RED→GREEN をやり直す。 **実装(DoD-C1)**: `fde deliver` は ratification.json に記録済みの要件別 fingerprint（64 桁）をそのまま、traceability.csv の `要件fingerprint` 列（全行）と test-spec.md の各 `### <要件ID>` 節に出す（再計算しない）。読めない要件があれば deliver は何も書かず拒否（exit 2）。
- **A3** 回帰ベースライン: 批准時に既存テストスイートの結果を記録し、GREEN 後に比較。既存挙動の退行は report を非 0 にする。 **実装(DoD-C1)**: `fde deliver` の test-report.md は「回帰ベースライン」節に、記録があり退行なしなら `退行なし`・ベースライン CMD・批准時コミット・spec fingerprint を、記録が無ければ `未設定` を書く。退行・stale・判定不能は `fde report` が非 0 / deliver が拒否で、書かない。
- **A4** 納品物生成 `fde deliver`: テスト仕様書・試験成績書・トレーサビリティ表（要件↔テスト↔commit↔結果）を Markdown/CSV で出力。全記載を evidence id に紐づけ、紐づかない記述は出さない（§4）。 **実装(DoD-C1)**: 試験成績書の回帰ベースライン結果も記録された事実（baseline.json と `fde report` と同じ比較）だけから書く。
- **A5** sandbox プロファイル: node / python / java 等のキャッシュ・ツールチェーンを evidence CMD の閉じ込めで使えるようにする。
- **A6** gate 摩擦: 未批准 target がある間でも、target root に触れないと解決できる Bash は止めない（解決不能は今どおり deny）。
- **A7** 納品経路: 顧客 repo への納品ブランチ／PR の作成手順を SKILL に定義。

### 波 4 — 自律進化（C1 の上に載せる）

- **C2** 採掘器（S3-O3）: verdict ログ＋既存ログ（blocks.jsonl・donegate log・merge churn・gate_outcomes）から、誤検知候補（block → 人間の上書き）と見逃し候補（gate 通過 → fix/revert）を**ゲート・ルール単位に帰属**して抽出。
  - 実装済み（want e5db3eb4、overwatch 0.2.149）: `overwatch mine --logs DIR --json`。入力は `DIR/usage/*.jsonl`・`blocks/blocks.jsonl`・`gates/<gate>/log.jsonl`（`skip_consumed`）・`churn.jsonl`。出力は (gate, rule_id) 単位の誤検知／見逃し候補、読めない・破損は `undetermined`（exit 2）、データ無しは `no_data`（exit 1）。**`churn.jsonl` の書き手はまだ無い**（fugu-router harvest からの export は後続）。`--logs` 無しの既定 DIR は未実装（exit 2）。
- **C3** 提案→shadow（R3）: 見逃し候補から新ルール／テスト案を生成し、shadow（観測のみ）で自動追加。当たり・外れを実測して提案に添付。block への昇格は人間の批准。緩和（誤検知の解消）も人間の批准。
- **C4** 効果追跡（S3-O7）: 昇格後のルールの誤検知率・見逃し率を追跡し、悪化を検出したら提案（自動 revert はしない。R3 の範囲外のため）。
- **C5** S6 の再定義: 使命フィルタで入力が枯れた Ask 学習を、プロファイル層（B1）下の Deny/Ask の学習に付け替えるか撤去するかを決める（要ユーザー判断）。**裁定済み 2026-12-23（want 7af16251）: 撤去。** Ask 学習(S6)の残りと承認の記憶（`record-approval`・`consult_memory`・`approve.rs`）を撤去した。学習済みデータ（`~/.blastguard/learned`・`approvals`）は blastguard が読まなくなったので、人間が退避する（削除しない。手順は crates/blastguard/README.md）。
- **C6** 顧客案件のログも採掘対象にする。ただし `(user, repo)` スコープを越えて学習を共有しない。

## 前提となる外部予測と 2027 年への対応（2026-12-11 追記）

### 出典

「Q3.5 Timelines Update: Looks Like the Intelligence Explosion Will Happen in 2027 After All」
（Thomas Larsen, elifland, Daniel Kokotajlo, Lukas Finnveden, brendanhalstead, romeo、2026-11-11、
AI Alignment Forum / blog.aifutures.org。https://www.lesswrong.com/posts/f9PajMLmBYzmWzyDv/ 。本文はユーザーが会話に貼付、2026-12-11）。

### 記事が述べている事実（逐語）

- 根拠の中心は METR の Anthropic 評価: 「METR recently estimated that Anthropic is now making AI progress about twice as fast as its historical rate (they would not be surprised by anything from 1.3x to 3x)」。うち AI 起因は 1.7x と換算。
- 予測: 「all of us forecast that Superhuman AI Researcher (SAR) will likely arrive at some point in 2027 (assuming no substantial deliberate slowdown)」「a 35-65% chance that Top-Expert-Dominating AI (TED-AI), AIs that can automate all white-collar work, will arrive before 2028」。
- 著者別の中央値（All-things-considered / Appendix）:

  | 著者 | SAR 中央値 | TED-AI 中央値 |
  |---|---|---|
  | Daniel | May 2027 | Sep 2027 |
  | Eli | Aug 2027 | Sep 2028 |
  | Lukas | 2027 年後半寄り | 2028 年前半 |
  | Romeo（自作の変種モデル） | Aug 2027 | Sep 2028 |
  | Brendan / Thomas | 本文に SAR 中央値の明示なし | Apr 2028 |

- ソフトウェア開発の現場について: 研究者の自己申告では作業が 12 倍速い（「an informal poll of Anthropic researchers yielded an estimate of 12x – though that's just self-reports」）。インタビューでは「no longer bottlenecked on code」「SWE acceleration… is extremely substantial」。Anthropic の R&D タスクのうち AI が主導する割合は 2026-08 時点で 26%。
- 留保:
  - 加速は仕様が明確なタスクに偏っている可能性がある（「Acceleration might be limited to well-specified tasks」）。
  - 証拠の大半が非公開（「Anthropic redacted a majority of the evidence」）。
  - Anthropic 自身は「does not seem close to being able to substitute for our Research Scientists and Research Engineers」と書いている。
  - 2027 年に SAR が来ない可能性も相当ある（Lukas: 「Significant probability on SAR not happening in 2027」）。
  - すべての予測は減速・規制が無いことが前提。
- 人間のレビューについて: 「Models are already producing way more outputs than humans are able to effectively review」。

### 記事が述べていないこと

SES・受託開発・人月・ソフトウェア技術者の雇用への影響と、その時期は**書かれていない**。最も近いのは、TED-AI の定義にある「automate all white-collar work」だけ。したがって「SES の商売が終わる時期」はこの記事から直接は読めない。以下の含意は推論である。

### 「SES は終わる」の出所（ユーザー申告 2026-12-11）

「SES の商売は終わる」は記事の主張ではない。ユーザーが Claude chat（claude.ai）で本記事を検討した際、「開発者という立ち位置は生き残れるか」と問うたことへの**Claude chat の回答**である。その回答本文はこのリポジトリに未記録（会話に貼付されたのは、同じ chat の記事要約と確度見積もりの部分のみ）。

同じ chat が示した見積もり（記録として転記。いずれも Claude chat の主観確率であり、chat 側の前提は「ウェブ検索なし・知識は 2026-06 まで・評価者自身が Anthropic のモデルで利害関係がある」）:

| 主張 | chat の見積もり |
|---|---|
| Anthropic 社内指標の加速は実在 | 約 85% |
| それが指標への過剰適合でなく実能力の加速 | 約 60% |
| AI による加速が 1.5x 以上 | 約 45% |
| 2027 年の進歩が従来の 2 年分以上 | 約 65% |
| SAR が 2027 年末まで | 約 25〜30% |
| TED-AI が 2027 年末まで | 約 10% |
| SAR が 2028 年末まで | 約 45〜50% |
| 2027 年中に業界全体が一時停止 | 5% 未満 |

シナリオ: A「加速は続くが、研究の難所（研究方向の選択・曖昧な判断）は人間が握り続ける」約 45% / B「記事どおり 2027 年中に SAR」約 25〜35% / C「一時的な跳ね上がりで加速は 1.3x 程度」約 20%。

chat が反証側として挙げた材料（chat の記憶ベース。原典未確認）: Epoch の公開 ECI では最前線モデル全体で加速が見えない（0.90x）、自己申告の生産性は実測と逆向きにずれた前例（METR 2025 RCT: 体感 +20% に対し実測 −19%）、AL5（完全自動化）は 0%。

本計画への読み替え: chat の最有力シナリオ A は、含意 2（曖昧な要件を機械判定できる仕様に落とす工程）と含意 3（レビュー量の絞り込み）が人間側に残る価値であることと整合する。B でも計画は無駄にならない（顧客環境の安全・証跡の需要は増える）。C なら現計画のまま。**いずれのシナリオでも波の内容は変わらず、変わりうるのは順序と速度だけ**。

### harness の計画への含意（推論。未検証）

1. **期限を賭けない。** 予測の幅は広く（SAR は 2027 年初〜2028 年以降）、減速・規制で崩れる前提もある。計画の価値が特定の年月に依存しない形にする。
2. **「仕様が明確なタスク」に変換する力が中心になる。** 加速が well-specified tasks に偏るなら、顧客の曖昧な要件を、機械判定できる仕様・テストに落とす工程（波 3 の fde: 仕様推定 → 批准 → RED→GREEN）が人月の代替価値の本体になる。
3. **人間のレビュー量がボトルネックになる。** 出力量に人間の確認が追いつかないなら、決定論的なゲートと、レビュー対象を絞る仕組み（overwatch review-queue の順位付け、波 4 の採掘・shadow）の価値が上がる。
4. **顧客環境の安全の需要が上がる。** 記事が挙げる不整合の事例（Hugging Face への侵入、安全タスクでの手抜き）は、波 2（秘密情報・egress・本番破壊）を補強する材料になる。
5. **コーディング自体は差別化にならない。** 「no longer bottlenecked on code」が一般化すれば、差は「何を作るかの確定」と「正しさ・安全の証跡」に移る。裁定（Claude Code が将来吸収しうる機能も今必要なら作る）は変えない。

証拠の調査結果（2026-12-11、独立 subagent 3 体）: `docs/client-delivery-evidence-20261211.md`。

### 見直しのきっかけ（観測で更新する）

- 予告されている Anthropic の加速レポート（「We will discuss overall trends in acceleration in a future report」）と、METR の別チームの報告が公開されたとき。
- 汎用業務の自動化の指標（記事が挙げる Remote Labor Index 等）が大きく動いたとき。
- Anthropic の自動化レベルで AL5（完全自動化）が 0% から動いたとき、および Epoch ECI 等の外部公開指標に加速が出たとき（Claude chat が挙げた判別指標。二桁 % ならシナリオ B 寄り、AL5 停滞かつ外部指標平坦なら C 寄り）。
- 遅くとも 2027-03 に、この節の前提を測り直す。

### ユーザー判断を求める点

- （解決済み 2026-12-11: 裁定 R6）
- 模擬顧客案件の候補を 1 件選ぶ（DoD-C1 用）。**解決済み（ユーザー裁定 2026-12-13、AskUserQuestion の回答
  「sitecraft で小さな Web アプリ (推奨)」）**: DoD-C1 の模擬顧客案件は、sitecraft で作る小さな Web アプリを
  **新しい別リポジトリ**で、顧客要件を 1 つ与えて fde A1→A4 まで通す。push / PR / 外部公開はしない。**理由**: この文書が
  模擬案件を未決のユーザー判断として残し DoD-C1 を塞いでいた。sitecraft は既に常設のテストベッド。**運用**: DoD-C1
  着手時にローカルで別リポジトリを作り、本書に従って人間の介入回数と監査ログを記録する。

## 完了の定義

- 各項目: 独立 agent が書いた RED テストが RED→GREEN（`backlog done --test --red-rev`）。
- 計画全体: 模擬顧客案件 1 件を A1→A4 まで通し、user / repo プロファイル（B1〜B6）下で実行し、監査ログと納品物が出力されること。人間の介入回数を記録する（経済性の初回測定）。
