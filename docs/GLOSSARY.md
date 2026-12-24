# GLOSSARY — claude-harnesses 用語・クレート早見表

> 目的: セッション開始時にこの1枚を読めば全体像がつかめる。各クレートの詳細は該当 `crates/<name>/README.ja.md` を必要時だけ読む（context 節約）。

## ドメイン用語

- **harness（ハーネス）** — Claude Code の挙動を型にはめる Rust クレート群の総称。この repo は「yukineko のハーネス一家」を単一ワークスペースで管理する。
- **plugin（プラグイン）** — `.claude-plugin/plugin.json` + `hooks/` + 同梱 `bin/` を持つ配布単位。1 クレート = 1 プラグイン。
- **hook（フック）** — `hooks/hooks.json` で宣言する Claude Code ライフサイクルイベント（SessionStart / UserPromptSubmit / PreToolUse / PostToolUse / Stop / SubagentStop / PreCompact / SessionEnd / Notification）へのフック。プラグインの発火面。
- **SKILL / スキル** — スラッシュコマンド（`/condukt` 等）として起動される LLM 手順。フックを持たず skill だけのプラグインは「manual」。
- **worktree** — condukt が並列タスクごとに切る git worktree。衝突解析で並列/直列にスケジュールし、実装後にマージする。
- **gate（ゲート）** — 条件を満たすまで Stop（完了宣言）を阻止する決定論チェック。propguard / reviewgate / precommit-audit など。
- **source↔executor** — タスクを供給する側（compass の一手・backlog キュー・scout 施策・hypothesis）と実行する側（condukt）を分ける設計軸。`/fde:loop` がこの2層を1ループで束ねる（旧 flow plugin は 2026-12-16 に撤去）。
- **driver（ドライバ）** — source→executor を回す統合ループ層。`/fde:loop` が現行のドライバ（旧 `/flow` shim は flow plugin ごと 2026-12-16 に撤去）。
- **PDO（Parallel Development Orchestration）** — 仮説駆動で並列に開発施策を回す枠組み。hypothesis がそのライフサイクル（作成・検証・棄却・出荷≠検証の追跡）を担う。
- **PDO session anchor（セッションアンカー）** — 各セッションが「今どの PDO 単位を担当し（scope＝触るファイル/glob・done_criteria＝完了定義）」を保持する仕組み。overwatch の `Lease` に scope/done_criteria を持たせ、（旧 flow が pick 時に `overwatch begin --scope/--done-criteria` で登録し `overwatch status` に可視化していた。flow は 2026-12-16 に撤去され、現行 `/fde:loop` の SKILL は `overwatch begin` を呼ばない — 2026-12-16 grep で 0 件）、ctxrot が guard で再注入（記憶喪失対策）、stuckguard が scope 逸脱を検知（drift 対策）＋heartbeat 便乗（誤 reap・奪取防止）、overwatch begin が scope_overlap/possible_duplicate を早期警告、condukt reconcile が二重完了を検知（exit 2）。設計は `docs/DESIGN-pdo-session-anchor.md`。
- **HOTL（Human On The Loop）** — 人間が随時点検・介入する運用モデル。harness-status がハンドオフを支援する。
- **autonomy gate / switch** — 自律運転時に人間ゲートを縮退させる仕組み。condukt の `state autonomy-check` / env `CONDUKT_AUTONOMOUS` / config で切替。
- **fail-closed（フェイルクローズド）** — **判定を持つ全コードに適用する不変条件**として扱い、特定クレートの閾値挙動の名前として扱わないこと。**判定不能（IO 失敗 / ロック取得失敗 / subprocess の異常終了 / パース不能 / panic / 空集合）を clean に写さず、必ず block か ask に解決する**こと。Result・Option を bool へ潰すときは、unwrap_or の既定値を必ず制限側（deny・block・true＝違反あり）にすること。反対の **fail-open**（「わからない」を「大丈夫」と記録してしまう既定バイアス）に倒さないこと。二値の verdict 型そのものが原因になりうる点は `crates/blastguard/src/model.rs:5`（「Three answers, not two.」＝二値型が「解析できない」を `Allow` に強制していた）が名指ししている。だから判定型は三値（`Allow`/`Ask`/`Deny`、`Clean`/`Violation`/`Undetermined` 等）を持つ。適用例: propguard の閾値ゲート、Stop ゲートの panic barrier（`crates/harness-core/src/gate/run.rs:186`「**fail closed**: block the stop and surface the crash」）、blastguard の `Decision::Ask`。
- **fail-soft（フェイルソフト）** — **前提ツールが不在**（＝存在しないことが判明している）ときに、機能を縮退させて継続すること。oracle は `tdd` 不在時に fail-soft。**fail-closed の例外ではない**: 「ツールが無い」は判定済みの事実であり「判定不能」ではない。**判定不能を fail-soft と呼んで通すのが典型的な誤用**なので、fail-soft を主張するコードは「無いことをどう確かめたか」を書くこと（spawn 失敗・空 stdout・非 0 終了は "無い" ではなく "わからない" 側）。
- **ask の非対話 hardening** — PreToolUse の `ask` は、人間がその場で答えられるときにしか意味を持たない。だから gate は `ask` を出してよいかを環境から判定し、出せないなら `deny` に倒す（`ask` を `allow` に倒すことは無い）。正典は `crates/blastguard/src/interactive.rs` の `resolve` である。上書き変数 `BLASTGUARD_ASK` は `never` なら出さず、`always` なら常に出す。`auto` または未設定なら、`CLAUDECODE=1` **かつ** `CLAUDE_CODE_ENTRYPOINT=cli` のときだけ出す（`CLAUDECODE=1` は headless でも立つので、それだけでは足りない）。それ以外の値（空文字・typo）は `never` と同じ扱い。blastguard 以外の gate（Python の guard を含む）がこの判定を要るときは、移植せず blastguard バイナリに問い合わせる設計とする（2026-10-03 の backlog e033c406 での決定。問い合わせ口は未実装）。移植すると本体ではなくコピーをテストすることになる（`interactive.rs` の `resolve` の doc comment）。
- **`.githooks/`** — `git config core.hooksPath .githooks` で有効化する versioned な git hooks。`pre-commit` は stdlib-only python3 のブロッキングゲート群（injectguard / fail-open-guard / doc-claims / test-weakening / version-lockstep / bump-on-change / secret-guard / raw-io-ratchet）を commit 時に走らせ、非0終了は commit を止める（fail-closed。`.githooks/pre-commit` 冒頭コメント参照）。`pre-push` は GATE_CRATES（blastguard/propguard/specguard/stuckguard/mutategate/overwatch/parallelguard の 7 crate。`.githooks/pre-push` の GATE_PATTERN が正典のコピーで、`scripts/rollout-plugins.sh` の GATE_CRATES 行と `scripts/check-gate-crates-sync.py` が機械照合する。2026-08-24 にユーザー裁定で撤去された taintguard はこの集合に含まれない）への変更を検知して Continuous-Audit ラウンド実行（`scripts/continuous-audit.sh --dry-run`）を勧める、advisory な fail-soft（常に exit 0、push を止めない）。両者を混同しない: pre-commit はブロッキング、pre-push はアドバイザリ。
- **jev / System One** — TypeSafe AI のモデル。テキストを生成せず**型付き・較正済みの判定**（Noul=確率 / Choice=選択+分布 / Score=ルーブリック）を返す。この repo では `jev` crate を通じて**advisory としてのみ**使う — CLAUDE.md 第7節により block/allow の権限を外部サービスに預けないため、ランキング・重複検出・注記までに限る。その制約は散文ではなく型で強制されている（`Advice` に clean 相当の variant が無いので「jev が承認した」と「jev が走らなかった」が区別不能＝キー不在が**構造的に** no-op）。配線してよいシーンと恒久的な除外リストは`docs/jev-integration-scenes.md` が正典。
- **F→P オラクル（再現性オラクル）** — condukt の完了ゲートが要求する有効な Fail→Pass 遷移（`condukt state check-oracle`）。これを伴わない fix/feature の verified 昇格を拒否する。
- **subscription-native** — API キー不要で Claude Code サブスクリプション内で完結する設計（compass / ctxrot / tdd 等）。
- **activation scope（発火スコープ）** — プラグインをフック頻度で分類する軸。**always-on**（毎ターン級のイベントを持つ）/ **event-scoped**（低頻度イベントのみ）/ **manual**（フックなし・skill か CLI 起動）。`harness-status plugins` が自動分類する。
- **golden eval** — `*.jsonl` の期待値でオフライン回帰検証する仕組み。evalkit が実行、curate（playbook→golden）と replaykit（trace→golden）が供給する。
- **span / trace** — condukt run の interpreter→worker→verifier を親子リンクした span 木（phase/model/ms/cost/status）。tracekit が記録・描画する。
- **usage telemetry** — plugin/hook/CLI/skill の利用回数を `~/.harness/usage/` に記録する常設観測（本文は書かない）。記録欠落の日は 0 でなく `unmeasured`。設計は [DESIGN-autonomous-harness.md](DESIGN-autonomous-harness.md) S1。
- **Ask learning loop（Ask 学習ループ）** — 人間が Ask に yes と答えた shape を learned Allow に昇格させる仕組み（`overwatch ask-learn`。**2026-12-14 廃止**: blastguard が Ask を出さなくなり入力が無いため overwatch 側のコマンドと Stop hook は撤去済み）。relay 再実行を main で本物の Ask にし、batch review で過去分を拾う。設計は [DESIGN-autonomous-harness.md](DESIGN-autonomous-harness.md) S6。
- **batch review（バッチレビュー）** — 全 session の `ask-hardened-to-deny` を shape 単位に束ねて人間に聞き、provenance=manual の OutcomeRecord を learned state に書く一括確認。S6-2。
- **provenance=manual** — 学習記録が対話 Ask ではなく batch review の人間回答由来であることを示す印。S6-2。
- **rule consolidation（ルール統合）** — 断片化・重複した判定述語を束ねる変更。**verdict 保存**（blocks.jsonl の replay で差分 0）を機械で検査してから merge する。S7。
- **fragmentation detector（断片化検出器）** — 同一ドメインの判定述語の分散を構文的に数える決定論的検出器。blastguard の shape 単位修正より先に入れる。S7-D1。
- **knowledge store（知識 store）** — 局所で観測した問題（`problem_key`）に紐づく、版管理・出典付きの学習データ置き場。外部由来は常に untrusted で、RED と批准無しに規則化しない。S8。
- **unlinked / undefined（連携）** — fugu-router episode の backlog 連携の 2 状態。`unlinked` は出荷後に id が運搬されなかった記録、`undefined` は出荷前の過去記録（backfill しない）。どちらも 0 や推測値にしない。S5 拡張。
- **unmeasured** — 「データ無し・測定不能」を表す表示値。0 / pass / 問題なしと区別する（fail-closed の表示側）。
- **reach_hash** — テストの call graph 到達集合（テスト本体＋到達コード＋include/fixture/build.rs 等の依存）の内容 hash。前回 pass と同一ならそのテストの実行は不適切（ユーザー裁定 2026-12-06）。判定不能は実行。S2。
- **call-graph test selection** — `reach_hash` が変わったテストだけ実行する選択。graph が決まらないときだけ file/crate 単位の fallback に落とし、発動は log に記録して測定する。S2。
- **testplan.toml** — `crates/<c>/testplan.toml` の `aggregate = [...]` で、その crate の結合/集約テスト target を宣言する。aggregate は completion phase で 1 回だけ実行する（ユーザー裁定 2026-12-06）。S2-T7。
- **判定不能述語（reach）** — 未知マクロ・非 std の derive/proc-macro・`include!`・解決不能 mod・実行時 env/設定の読み取り等、call graph で到達を確定できない形を列挙した純関数。該当テストは常に実行。S2-T3。
- **AI Optimizer / 自己改善ループ** — 観測 ledger→決定論的採掘→提案（型>gate>test>skill>prose）→独立 RED→held-out replay→批准→効果追跡/revert。evalkit/curate/replaykit/tracekit/trajectoryeval が評価基盤。S3。
- **held-out replay** — 時間分割した corpus の新しい側で候補変更を再生し FP/FN を測る評価。generator≠scorer。
- **prose→mechanism 昇格** — 同一是正が ≥2 session で再発し検査可能な述語にできるものを hook/gate へ移し、CLAUDE.md には 1 行ポインタだけ残す規則。S4。
- **memory frontmatter** — memory ファイルの機械可読メタ。キーは frontmatter の `metadata:` の内側に置く（status / supersedes / enforced_by / expires）。`enforced_by` は単一値またはリストで、各項目は `<kind> <target>` または `<kind>:<target>`（kind は mechanism / backlog / doc、`doc` の `#fragment` は実在検査で除く）。置換は `status: superseded` + `supersedes`。書き込み時に `crates/memgate` が検査する（実在までで、強制の正しさは検査しない）。S4。

## クレート一覧（プラグイン）

| クレート | 分類 | 一言 |
|---|---|---|
| injectguard | advisory | Read/Bash/MCP のツール出力に埋め込まれた prompt-injection 文言を PostToolUse で検出し、`additionalContext` で警告して監査ログへ追記する（ブロックしない・常に exit 0）。パターンは `scripts/oracles/prompt_injection_oracle.py` から移植 |
| answerlang | always-on | 回答・結論をユーザーの言語で出させる。SessionStart/UserPromptSubmit で対象言語を注入し、Stop で最終回答の文字体系比率が閾値未満ならブロック（再入は有界）、`AskUserQuestion` の PreToolUse で質問文・選択肢も同様に判定し deny |
| ~~autoflow~~ | — | 削除済み（stage 3 piece 15）。機能は fde（`fde stop-gate` / `prompt-submit` / `pre-compact`）へ移った |
| backlog | manual | クロスプロジェクト・タスクキュー（`/backlog` skill + SessionStart 通知 + binary） |
| beacon | always-on | ターン完了・入力待ちをデスクトップ/Slack/webhook 通知する |
| benchkit | manual | ベンチ回帰＋SWE-bench ランナー。auto-gate 通過変更を無作為抽出し厳格監査へ回す事後サンプリング較正ループ（auditsample）を含む |
| blastguard | always-on | システムに害があるかもしれない Bash/ファイル操作だけを PreToolUse で deny する（指針 `docs/specs/blastguard-policy.md`。コマンド安全性の判定のみ。2026-11-17 に classify/diffrisk は riskgrade、retro/log は overwatch、blocklog/callgraph は harness-core へ移設） |
| budgetguard | always-on | Stop でセッション/日次のコスト上限を監視し超過ターンを阻止する |
| cmdstyle | always-on | 長い・複雑な Bash コマンドを書かせない指示を SessionStart と SubagentStart の `additionalContext` で注入する（判定はしない。書かれたコマンドを断るのは blastguard） |
| compass | always-on | condukt 上流のゴール再接地＋次の一手導出（subscription-native） |
| condukt | always-on | interpreter/researcher/worker/verifier + Rust binary の決定論オーケストレーションエンジン（cross-task lessons ライフサイクル＋`learning-signal` 計測集計を内蔵） |
| context-governor | always-on | 組込みコンパクションの薄い制御層（pin + lossless-recall + retrieval + tool-hygiene） |
| ctxrot | always-on | context 劣化ガード（検出・救済・復元・蒸留＋load/pin/drop 制御） |
| curate | manual | fugu-router playbook を evalkit の versioned golden データセットへ昇格する |
| daily | always-on | SessionStart で登録シェルタスクを 1 日 1 回だけ実行し所見を注入する |
| daily-report | manual | git ログ＋session-insights の record ノートを日次1枚の日報に合成し Obsidian へ書き戻す skill（`daily` とは別物：あちらはタスク実行、こちらは日報生成） |
| deepwiki | manual | リポ構造マップから `.deepwiki/*.md` アーキテクチャ wiki を自動生成する |
| difflog | always-on | SessionStart で HEAD をスナップショット、SessionEnd で git diff サマリを記録する |
| evalkit | manual | golden `*.jsonl` を実行し契約劣化で非ゼロ終了するオフライン回帰評価ハーネス |
| fde | always-on | 未知リポから逐語証拠付き spec を推定・批准後 RED→GREEN。PreToolUse fail-closed で批准前編集ブロック |
| fugu-router | always-on | 検証実績から cheap-first でモデル選択する per-model ルーター |
| gauge | always-on | Stop でトークン/コスト/ツール呼び出し/レイテンシをローカル計測する LLMOps テレメトリ |
| harness-status | always-on (実質サイレント) | HOTL 手動点検の統合ダッシュボード（CLI 専用）＋hook binary 欠損時のみ警告する軽量 SessionStart hook 1本（健全時は無出力） |
| hypothesis | always-on | PDO 仮説のライフサイクル管理（作成・検証・棄却・compass 紐づけ） |
| interventions | always-on | 人間の介入（Ask への回答 H3・skip/`--no-verify` H4・出荷 H5・発話 U、手動で H1/H2/H6/H7）を `~/.interventions/log/` に種類別記録し `report` で件数を出す。読めない行・書き込み失敗は `unknown`/exit 2 で 0 件と偽らない（仕様 `docs/specs/interventions.md`） |
| jev | manual | jev (TypeSafe AI System One) の **advisory 専用**ラッパ。型付き・較正済み判定（Noul/Choice/Score）をランキング・重複検出・人間向け注記にだけ使う。**subscription-native ではない**（課金される第三者クラウド API）ため `TYPESAFE_API_KEY` が無ければ**ネットワーク呼び出し 0 回**で何もしない。`Advice` に clean 相当の variant が無く `Verdict` と結合しないので、ゲート権限を構造的に持てない（第7節）。配線可否の正典は `docs/jev-integration-scenes.md` |
| memgate | always-on | auto-memory ディレクトリへの Write/Edit/MultiEdit/NotebookEdit を PreToolUse で検査する（Bash は blastguard が閉じる）。`MEMORY.md` 以外は S4 語彙の `enforced_by`（`<kind>:<target>`）か `status: superseded` + `supersedes` が必須で、宣言した対象の書き込み時点の実在を確かめ（確認できなければ ask）、`MEMORY.md` は索引行だけ、ディレクトリ総量 10240 バイト超の間は増やす書き込みを deny する（ラチェット）。判定不能は deny。実在のみ検査し mechanism が実際に強制しているかは検査しない。GATE_CRATES 未登録 |
| overwatch | always-on | project-global 実行台帳＋cross-session 重複ガード（begin 同一 key で live 他 session を skip）＋PDO 進行管理ビュー（各session/backlog/hypothesis/condukt run/compass gap を fail-soft 集約）＋操作(pause/resume/reassign/reap)＋PDO session anchor（Lease に scope/done_criteria、`begin --scope/--done-criteria`、`lease --session`、begin が scope_overlap/possible_duplicate を早期警告） |
| parallelguard | always-on | マシン負荷で tool 呼び出しを止める gate と、全セッション共通の subagent 台帳（GATE crate。2026-12-10 裁定で旧 Bash/subagent の in-flight 数プールは廃止）。PreToolUse の `gate` が PSI some avg10 >= 60.0 または MemAvailable < 1 GiB（測れない場合も）を過負荷として最大 `PARALLELGUARD_WAIT_BUDGET_MS` 待ち、下がらなければ「再試行」付きで deny する。ただし負荷で止めるのは main の `Task`/`Agent`（新規 subagent 起動。セッション横断 FIFO 列で先頭から順に通す。放置 ticket は 1 件あたり最大 90 秒）と subagent 内の全ツール（過負荷の間は一時停止、同じ操作を再試行）だけで、main の Agent/Task 以外のツールは負荷で止めない（素通し。負荷軽減の prompt・操作を止めない必須条件。2026-12-22 裁定）。`Task`/`Agent` は測定した負荷から動的に決まる上限の台帳 slot も取る。PostToolUse(Agent\|Task) の `post` が slot を結びつけ/返し、`SubagentStop` が返し、ターン境界の `boundary` は死んだ持ち主・期限切れの回収だけ（background subagent は SubagentStop まで保持）。判定不能（payload 不正・負荷測定不能・台帳 IO 失敗・panic・binary 欠損）は deny（PreToolUse の「無出力 exit 0」は allow そのものなので、沈黙は degrade として使えない）（parked） |
| playbook | always-on | UserPromptSubmit で関連アトミックノートを予算内でコンテキスト注入する |
| precommit-audit | always-on | Stop で汎用＋プロジェクトルールを diff に照合し clean まで完了を阻止する |
| propguard | always-on | done_criteria から 3–5 個の意味的不変条件を導出し fail-closed で Stop を検証する |
| refactor | manual | 肥大ファイルを 1 コミット 1 モジュールの純粋移動で分割し、各ステップを stdlib 証明ツール（ordered / multiset / tests compare、exit 0/1/2）で挙動保存と示す返済 skill（`/refactor` のみ。ゲートではない） |
| replaykit | manual | tracekit の run trace を evalkit golden へ再生する回帰ハーネス |
| reviewgate | always-on | Stop で diff をレビューするコードレビューゲート（既定 mode=off で何もしない。inject/subprocess は opt-in） |
| runbook | always-on | UserPromptSubmit で `!name` マクロを repo 手順（`.runbook/<name>.md`）に展開する（plugin 名 runbook） |
| schemaguard | manual | source→executor 境界で LLM 構造化出力を宣言 schema 検証し 1 回 re-ask するゲート |
| scout | manual | 5レンズ並列監査で施策を生成し backlog へ積んで /fde:loop へ渡す SOURCE |
| session-insights | always-on | セッション単位でツール/ターン/ファイル/サイズ・カテゴリを集計、Obsidian 記録も可 |
| session-master | always-on | 同じ git common dir のセッション群で 1 つを master に選び、push・rollout・main への merge・relay の裁定を master に限る。member の Bash は PreToolUse で Deny して master の queue に積み（直列処理・results で返送）、member 同士の SendMessage は Deny。判定不能は Deny |
| specguard | always-on | 仕様↔実装の整合を監査する read-only ハーネス（subscription-native）＋ polarity synonym guard の段階的 ratification ＋ spec-map ストア |
| stuckguard | always-on | PostToolUse で反復操作・編集スラッシュを検知しエスカレーションする（Jaccard near-repeat ＋ progress-score 3信号 stall advisory ＋ escalation 時の lesson write/retrieve） |
| tdd | always-on | RED→GREEN 証跡（tdd red, green, verify, oracle）。Stop フックは撤去済み |
| tracekit | manual | condukt run を span 木として記録・描画し OTel GenAI-semconv JSON を export するトレーサ |
| trajectoryeval | manual | worker が辿った tool-call 経路を期待軌跡と照合する trajectory-match verifier。`tier` サブコマンドはリスク階層化 e2e 検証（core allowlist に載る core フローは毎回 structured-data/fuzzy diff、非 core は existence/seeded sampling）を持ち、fuzzy 閾値超過ドリフトは needs-human（exit3）にエスカレートする |

## 非プラグイン

- **harness-core** — 全プラグインが共有する不変インフラの単一ソース（ビルド時依存。各バイナリに静的に焼き込まれる）。`model_policy` はモデル選択の単一表（fable/mythos 禁止・実装は sonnet・sonnet の verifier は常に opus）。
- **mutategate** — このワークスペース用の mutation-testing kill-rate ゲート（内製ツール・配布しない）。
- **progeffect** — 埋め込み program（Python）を本物の parser（rustpython-parser 0.4、malachite なし）で読み、effect（shell 実行・process 実行・literal path のファイル操作）とその shell の綴りを返す純粋 lib（配布しない・blastguard の stage S5 にリンク。将来 script-quarantine plugin も使う。読めないものは Undetermined）。
- **riskgrade** — 計画 action の段階的 risk/reversibility 分類（`classify`）と diff-level リスク信号（`diffrisk`。機微パス glob／公開シンボル変更）の純粋 lib（配布しない・condukt にリンク。2026-11-17 に blastguard から移設）。
- **integration-tests** — ワークスペース横断の結合テスト専用クレート（プラグイン面なし）。

## さらに読む（docs/）

- [OVERVIEW.md](OVERVIEW.md) — 全体設計・プラグイン一覧・フック早見表
- [gate-taxonomy.md](gate-taxonomy.md) — 全ゲート（Stop フック群 + `scripts/check-*.py`）を実装正しさ／テスト適合性／総合判断の3階層＋トリガー種別で分類した一覧
- [USAGE.md](USAGE.md) — セッションを開いてから打つ典型パターン集
- [AGENTIC-CODING-GUIDE.md](AGENTIC-CODING-GUIDE.md) — condukt を背骨にプロジェクトを回すガイド
- [plugin-activation-scopes.md](plugin-activation-scopes.md) — 各プラグインの発火スコープ分類（always-on / event-scoped / manual）と分類ルール
- [plugin-dependency-graph.md](plugin-dependency-graph.md) — プラグイン間の依存グラフ
- [stop-gate-latency.md](stop-gate-latency.md) — Stop ゲートの遅延測定
- [e2e-autonomy.md](e2e-autonomy.md) — end-to-end 自律ループ
- [condukt-context-flow.md](condukt-context-flow.md) — condukt のコンテキストフロー
- [context-optimization.md](context-optimization.md) / [context-optimization-flow.md](context-optimization-flow.md) — コンテキスト最適化の設計と流れ
- [fork-subagent-type.md](fork-subagent-type.md) — fork（subagent_type）の定義・context rot・監査独立性
- [design-delegation-strategy-measurement.md](design-delegation-strategy-measurement.md) — fork/inline 選択のコスト最適性を計測する設計（`fork-subagent-type.md` の後続）
- [jev-integration-scenes.md](jev-integration-scenes.md) — jev (TypeSafe System One) をどのシーンに配線してよいか／恒久的に配線しないか（Tier A/B/C）
- [DESIGN-autonomous-harness.md](DESIGN-autonomous-harness.md) — ハーネス自身の開発を自律化する設計（S0 ロードマップ / S1 利用 telemetry / S2 テスト call-graph 選択 / S3 AI Optimizer / S4 prose 肥大防止 / S5 拡張 fugu-router↔backlog 連携 / S6 Ask 学習ループ / S7 ルール統合 / S8 知識獲得）
- [backlog-tag-taxonomy.md](backlog-tag-taxonomy.md) — クロスプロジェクトで繰り返し発生する作業種別（worktree-hygiene / deploy-verify / network-infra 等）向けの共通 backlog タグ規約
