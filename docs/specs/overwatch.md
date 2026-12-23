> **REVIEW-NEEDED** — この仕様は実装から逆算生成した draft。人間レビューまで正典として扱わない。

# overwatch 仕様

## 概要

`overwatch` は、プロジェクト全体（cross-session）の実行レジストリと dedup ガード、および PDO 進捗ビューを
束ねるハーネスである。中核は `store::Lease`（key→保有 session の claim）を `<base>/<project-key>/overwatch/`
配下の `leases.json` に永続化し、ライフサイクルを `events.jsonl`（append-only）へ記録すること。単一 Rust
バイナリ + 2 フック（SessionStart / Stop、ともに `overwatch status` を注入）で動き、サブスクリプション
ネイティブ（追加 API key 不要）。dedup 契約は「`begin` が別 live session に保持されたキーへ試行したら
skip JSON を stdout に出して exit 1」で、呼び出し元は先へ進んではならない。`status`/`sessions` は overwatch
台帳に加え backlog / hypothesis / condukt / compass を fail-soft にシェルして集約する（`aggregate::build`）。
pause/resume/reassign の制御面は下流（condukt）へ委譲するが、人間承認（HOTL）はバイナリ内ではなく
`/overwatch` skill 側に置く。

**partial/stub 注意（実装が README/SKILL に未追随）**: (1) TTL は `store::LEASE_TTL_SECS` に **1800 秒
(30 分) ハードコード**で、README/SKILL が謳う「既定 5 分・`overwatch.toml` で設定可能」は未実装（config
モジュール・toml 読み込みは存在しない）。(2) `overwatch install` コマンドは無い（README の手動インストール
手順は未実装）。(3) `store::init()` は no-op プレースホルダ。(4) `store.rs` の docstring は保存先を
`~/.overwatch/...` と書くが、実装は `harness_core::config::base_dir("overwatch")`（既定
`~/.local/share/claude-harnesses`）。(5) `reap --ttl-secs`/`--session` 等 SKILL 記載のフラグは CLI に無い。

## 不変条件

- **dedup 契約（ハード不変条件）** — `lease::begin` は load → `reap_stale` の後 `store::is_held_by_other`
  が真（別 session_id かつ非 stale）なら holder 情報を含む skip JSON を print し `std::process::exit(1)`。
  同一 session の再取得は冪等で、`claimed_at` を保持して heartbeat のみ更新する。
- **liveness = heartbeat TTL** — lease の生死は保存 pid ではなく `heartbeat_at` の鮮度で判定する
  （`store::is_stale`＝`now - heartbeat_at > LEASE_TTL_SECS`、`saturating_sub`）。crash/hang した session は
  heartbeat が止まり stale 化し、`reap`/次 `begin` の `reap_stale` で除去される。
- **fail-closed 永続化** — `load_leases` が空のレジストリを返すのはファイルが本当に無いときだけで、読めない・壊れた JSON は `Err` を返す（次の read-modify-write が他セッションの lease を空で上書きしないため）。
  `save_leases` は temp + rename の原子的書き込み。`read_events` は不正行を捨てて読める分だけ返す。
- **fail-soft 集約** — `aggregate::build` は infallible。台帳ロード失敗、下流バイナリ（backlog/hypothesis/
  condukt/compass）の欠落や非ゼロ終了はすべて `shell_soft` が `None` を返して該当セクションを省くだけで、
  turn を落とさない。
- **制御面は fail-closed & 監査必須** — `control::{pause,resume}` は下流 condukt が無い/非ゼロでも
  panic せず（`run_fail_soft`）、成否にかかわらず `record_control_event` で overwatch 台帳へ `running`
  イベント（`title = "control:…"`、`ok=true|false`）を追記したうえで、失敗時は非 0 で終了する。
  `reassign` は lease lock が取れない・root 解決不能・キー未保持のとき何も記録せず非 0 で終了する。
  HOTL 承認自体はバイナリでなく skill が担う。
- **決定論的順序** — `LeaseRegistry` は `BTreeMap`。`roster_from_leases` は session_id でソートされ、
  出力・シリアライズは決定論的。

## 振る舞い

CLI は `clap` の `Command` enum（`main.rs`）で定義。ledger/lease 系はすべて `store::now()` と cwd から
解決した `<base>/<project-key>/overwatch/` を土台にする。

- **`begin --key --title [--session] [--scope <csv>] [--done-criteria <text>]`** — キーを排他 claim
  （上記 dedup 契約）。成功時は `Lease` を挿入し `Started` イベントを追記。session_id は `--session` →
  env `CLAUDE_CODE_SESSION_ID` → `pid-<pid>` の順、run_id は env `OVERWATCH_RUN_ID` → `run-<now>`
  （`lease::resolve_session_id`/`resolve_run_id`）。`--scope` はカンマ区切りの files/globs（省略時は空 =
  scope 未確定）、`--done-criteria` は完了定義を lease の PDO-anchor フィールドに格納する（§4.1）。
  **成功時（exit 0）に advisory な success summary JSON を stdout へ出力する**（既存の exit code 契約
  0=成功/1=同 key 保持中は不変）: `{"scope_declared":bool, "scope_overlap":[{key,title,scope}],
  "scope_undeclared":[{key,title}], "possible_duplicate":[{key,title,similarity}]}`。`scope_overlap`（§4.5）は scope が重なる別 key の live lease を粗い
  glob-prefix マッチで列挙する早期警告（非 blocking。厳密判定は condukt の conflict-check）。
  `possible_duplicate`（§4.6a）は title/done_criteria が語彙的に類似する（Jaccard ≥ 閾値、既定 0.6、
  env `OVERWATCH_DUP_THRESHOLD` で上書き可）別 lease を `harness_core::lessons::text_similarity` で
  列挙する。いずれも既定は空配列で exit code を変えない。scope が空の lease は「重なり無し」には
  畳まず `scope_undeclared` に列挙する（未宣言は判定不能であって非衝突ではない。backlog 56eb3f9a）。
  自分の scope が空なら `scope_declared:false` となり、全 peer が `scope_undeclared` に並ぶ。
  どちらのリストにも出ない peer は「scope を宣言済みで重ならない」ことを意味する。
- **`lease --session <id> [--json]`** — 指定 session が保持中の live lease（PDO anchor）を1件返す
  （複数保持なら最も直近に claim したもの＝`pick_session_lease`）。無ければ exit 1 で無音終了する
  （fail-soft）。§4.3 の ctxrot anchor 再注入の read path。`--json` で `Lease` を JSON、無指定なら
  `<key> — <title>` を印字する。
- **`run --key [--note]`** — 保持中 lease の `heartbeat_at` を更新し `Running` イベント（note を status に）を
  追記。キー未保持のときは派生 id でイベントのみ記録する。lease lock が取れない・lease root が解決できないときは何も書かず非 0 で終了する。
- **`heartbeat --key`** — lease があれば TTL リセットし `{"refreshed":1}`、無ければ `{"refreshed":0}`。lease lock が取れない・lease root が解決できないときは非 0 で終了する。
- **`end --key --status`** — `--status` は `done` か `abandoned` のみ（それ以外は非 0 で拒否し lease は保持のまま）。
  `Ended` イベント（終端 status）を記録してから lease を remove。キー未保持・lock 不成立・root 解決不能は
  何も書かず非 0 で終了する。
- **`reap`** — stale lease を全削除し `{"reaped":N}` を出力。lock 不成立・root 解決不能は非 0。
- **`status [--json]`** — `aggregate::build` の `ProgressView` を人間可読 5 セクション（Sessions / PDO
  hypotheses / Backlog / Condukt runs / Compass gap）または pretty JSON で表示（`render::status`）。
  SessionStart フックの注入先（Stop フックからは撤去済み。user ruling 2026-10-27）。Sessions セクションは
  lease roster に加えて presence セッション（下記「session presence」）を表示する。
- **`sessions [--json]`** — lease roster と presence セッションを表示（`render::sessions`）。`--json` は
  `{sessions, active_sessions[, undetermined]}`。どちらかの source が読めないときは `undetermined` に載せ、
  bare な `[]` を出さない。
- **`presence`** — hook 専用。stdin の Claude Code hook payload を presence registry に記録する（下記）。
- **`pause --run` / `resume --run`** — `condukt state pause|resume --run <id>` へ委譲（`control`）。condukt が失敗したら非 0 で終了する。
- **`reassign --key --to`** — 現 lease を release（load→remove→save）し、新保有者 `to` を監査イベントに記録。キー未保持・lock 不成立・root 解決不能は非 0。

## module 責務

- **`store`** — lease 永続化・liveness 判定の中核。`Lease`（`key`/`title`/`session_id`/`run_id`/`claimed_at`/
  `heartbeat_at` に加え、PDO-anchor の `scope: Vec<String>`・`done_criteria: Option<String>` を
  `#[serde(default)]` で保持——既存 `leases.json` と後方互換）、`LeaseRegistry`（`BTreeMap`）、
  `LEASE_TTL_SECS`(=1800, ハードコード)、`storage_root`
  （`harness_core::{config::base_dir, projkey}` で解決）、`load_leases`/`save_leases`(原子)/`append_event`/
  `read_events`、`is_held_by_other`/`is_stale`/`reap_stale`/`now`。`init` は no-op プレースホルダ。
- **`durable`** — store 書き込みの耐久化。`write_durable(path, tmp, bytes)` が temp を作成→`write_all`→
  `sync_all`（fsync）→close→`rename`→親ディレクトリの fsync（unix のみ）の順で書く。どの段の失敗も
  `Err` で返し、rename 前の失敗では temp を消す（握りつぶさない）。`presence.json`・`subagents.json`・
  `leases.json`・`active_changesets.json`・audit rounds・JSONL の全 store 書き込みがこれを通る（status
  cache だけは従来どおり best-effort）。fsync 無しの temp+rename はクラッシュ後に全 NUL のファイルを
  残しうる（2026-11-16、`presence.json` が 32322 バイトの NUL で観測）。
- **`event`** — ライフサイクルモデル。`EventKind::{Started,Running,Ended}`（lowercase serde）と
  `LifecycleEvent`（`kind`/`key`/`title`/`session_id`/`run_id`/`ts`/optional `status`）＋ビルダ。制御専用の
  kind は無く、`control` は `Running` を流用する。
- **`lease`** — lease ライフサイクルのコマンド実装（`begin`/`run`/`end`/`heartbeat`/`reap`/`lease`）と
  `resolve_session_id`/`resolve_run_id`。dedup 契約（exit 1 + skip JSON）の実行点。`begin` の PDO-anchor
  advisory（`scope_overlap` の glob-prefix overlap＝`scopes_overlap`/`glob_prefix`、`possible_duplicate`
  の fuzzy 近似重複＝`anchor_text` + `text_similarity`、閾値 `duplicate_threshold`＝既定
  `POSSIBLE_DUPLICATE_THRESHOLD`(=0.6)、env `OVERWATCH_DUP_THRESHOLD` で上書き可）と、
  `lease_for_session`/`pick_session_lease`（session の現在 anchor 選択）を含む。
- **`aggregate`** — 状態射影。`ProgressView` とサブ構造（`SessionRoster`/`LeaseInfo`/`BacklogSummary`/
  `HypoBuckets`/`RunRow`）、純パーサ（`roster_from_leases`/`parse_backlog`/`bucket_hypotheses`/
  `parse_condukt_runs`）、fail-soft シェル（`shell_soft`）、`build`（infallible 集約）。
- **`render`** — `ProgressView` の人間可読 / JSON 整形（`status`/`sessions` と各 `format_*`）。
- **`stalled`** — `status` が表示する停滞 subagent の走査（backlog 938e1004）。`$HOME/.claude/projects/<slug>/<session>/subagents/agent-<id>.jsonl` の最終エントリが assistant の
  `tool_use`（後続の `tool_result` 無し）かつ mtime が `STALL_SECS`(=300) 以上古いものを `Stalled`
  （agent id・idle 分・pending command）として列挙する。報告のみで kill/restart はしない。signal は
  transcript の mtime と最終エントリであり output-file サイズではない。読めない・最終エントリを parse
  できない transcript と NotFound 以外のディレクトリ読み取り失敗は `Unknown`（理由付き）として列挙し、
  省略も clean 扱いもしない（fail-closed）。projects/subagents ディレクトリが NotFound のときだけ「列挙なし」。
- **`control`** — 制御面。純 argv ビルダ（`pause_cmd`/`resume_cmd`）、argv 実行（`run_fail_soft`。成否を bool で返し、呼び出し側が失敗を非 0 終了に写す）、
  監査追記（`record_control_event`）、`pause`/`resume`/`reassign`。HOTL 承認は skill 側。
- **`lib`** — テスト・他クレート向けに `event`/`store` を re-export する薄い公開面。
- **`presence`** — 自動 session presence（下記「session presence」）。hook payload の parse・
  `presence.json` の読み書き・`liveness`・`prunable`。

## session presence (自動 session 可視化, backlog 37db5d14)

`overwatch begin` を呼ばない素の対話セッションも `overwatch status` / `sessions` に現れるようにする層。

- **registry** — `presence.json`。`leases.json` と同じ `storage_root`（main worktree root で key した共有
  store）に置くので、linked worktree で登録したセッションも main checkout から見える。entry は
  `session_id` → `{session_id, cwd, worktree, transcript_path, written_paths, worktrees, last_seen, ended}`。
  top-level の `cwd` / `worktree` は「その session id で最後に見た payload」の表示用であって書き込みパスの帰属ではない。
  帰属は `worktrees`: `projkey::repo_root(各イベント自身の cwd)` → `{cwd, written_paths, last_seen, ended}`。
  同じ session id を複数プロセスが共有しても（例: 別 checkout での `claude --continue`）、各書き込みは
  そのイベントの cwd の worktree に記録される（プロセス祖先は識別に使わない）。top-level `written_paths` は
  0.2.109 より前の legacy entry 専用で、書いた worktree が記録されていないため `status` は
  `worktree_undetermined`（worktree 空）として列挙する — どの worktree にも推測で帰属させない。
- **書き手（hooks）** — `hooks/hooks.json` の `overwatch presence` が SessionStart（slot 登録）・PostToolUse
  （matcher `Edit|Write|MultiEdit|NotebookEdit`、`tool_input.file_path` / `notebook_path` を
  該当 worktree slot の `written_paths` に重複なく追加）・SessionEnd（その worktree slot の `ended = true`。
  entry の `ended` は全 slot が ended のときだけ true）で走る。同一 worktree・同一 session id の 2 プロセスは
  1 slot に合流するので、片方の SessionEnd で両方 ended になる（既知の限界）。書き込みは lease lock
  （`LeaseLock::acquire_strict`）下で temp + rename。
- **active_sessions** — `(session_id, worktree)` ごとに 1 行。legacy の未帰属パスは別行（`worktree_undetermined`）。
- **liveness** — transcript の mtime と `LEASE_TTL_SECS` を比べる: TTL 内 = `live`、超過 = `stale`、
  transcript が無い・読めない・60 秒超の未来 mtime = `unknown`、SessionEnd 受信済み = `ended`。
  `unknown` は live として扱わず、黙って省略もしない（表示する）。
- **pruning** — 書き込みのたびに `prunable`（`last_seen` が `PRUNE_AFTER_SECS`(=24h) より古く、かつ
  liveness が `live` でない）entry だけを削除する。live な entry は `last_seen` が古くても消さない。
- **undetermined** — `presence.json` が壊れている・読めないとき、`presence` hook は registry を空で
  上書きせず stderr に理由を出して非 0 終了する。`status` / `sessions` は source `active_sessions` を
  undetermined として記録し、テキストは `(unknown: ...)` を出して `(none)` を出さない。status cache は
  `presence.json` の mtime が cache 構築以降、または観測できないときに無効化される。

## subagent registry と per-agent liveness (`overwatch subagents`, backlog afd18dc0)

`crates/overwatch/src/subagents.rs`。subagent の起動・停止を記録（RECORD）し、session 単位で各 agent の
生死を分類する（CHECK）。実装を読んだ上での記述であり、意図ではなくコードが実際にやることだけを書く。

- **CLI** — `overwatch subagents --session <id> [--stall-secs N] [--json]`。`--stall-secs` の既定は 600、
  clap の範囲は `1..=86400`。cwd は `std::env::current_dir()`。終了コードは clean なら 0、それ以外は 1
  （`run_cli` は 2 を返さない。2 は clap の usage error 用）。`--json` は `CheckReport`
  （`clean` / `session` / `stall_secs` / `agents[]` / `error`）。`agents[]` の `agent_id` / `state` /
  `final_text` は condukt が読む契約フィールド。テキスト出力は `clean` / `NOT clean` と agent ごとの
  `<id> <state> — <reason>`。JSON の serialize 失敗は `{"clean":false,...}` を出力して終了コード 1。
- **RECORD（書き手）** — `hooks/hooks.json` が `overwatch presence` を PostToolUse（matcher `Agent|Task`）と
  `SubagentStop` にも配線する。`presence::record` は `subagents::applies(payload)`（`SubagentStop`、または
  `tool_name` が `Agent`/`Task` の PostToolUse）のときだけ `subagents::record_locked` を呼び、
  presence.json への記録とは独立に実行する。どちらか一方が失敗してもフックは失敗（Err）にする。
  記録先は `subagents.json`（`presence.json` と同じ `store::storage_root`＝main worktree root で key した
  共有 store）で、`session_id -> agent_id -> AgentRecord`。書き込みは lease lock 下で temp + rename。
  - PostToolUse Agent/Task: `tool_response.agentId` が起動された agent。payload トップの `agent_id` は
    起動元（nested launch）で、無ければ `launcher = None`（main thread 起動）。`tool_response.status` を
    `launch_status`（`async_launched` / `completed`）として保持。`description` / `subagent_type` /
    `tool_use_id` / `outputFile` を記録。transcript は session transcript から
    `<dir>/<session>/subagents/agent-<id>.jsonl` を導出。
  - SubagentStop: `agent_id` / `agent_transcript_path` / `last_assistant_message` を記録し `stops` を加算。
    stop は「result が届いた」ことではない（turn が終わっただけ）。
  - 記録すべきイベントなのに識別フィールドが無い（`session_id` 無し、SubagentStop に `agent_id` 無し、
    PostToolUse に `tool_response.agentId` 無し）場合は `bail!`（黙って捨てない）。
  - pruning: 最後のイベントが `PRUNE_AFTER_SECS`(=30 日) より古い session を、次の hook 書き込み時に落とす。
    落とされた session の check は「record 無し」で clean にならない。
- **liveness 分類（CHECK）** — `classify` は次の順で評価する（上が優先）。
  1. 永続化済み `delivered`、`launch_status == "completed"`（同期起動）→ `done`。
  2. transcript が無い: `stops > 0` なら `ended_undelivered`（`final_text` は harvested → stop payload の
     `last_assistant_message`）、そうでなければ `undetermined`。transcript が読めない → `undetermined`。
  3. transcript が parse できない（途中の不正 JSON 行、message entry の timestamp 不正）→ `undetermined`。
     改行で終わらない最終行の不正 JSON のみ並行書き込み中として skip。
  4. transcript 内に SubagentHandback の成功 tool_result（`is_error` でなく、本文が JSON で
     `"success": true`）→ `done`（`delivered` として書き戻す）。
  5. SubagentStop が最後の assistant entry / tool result 以降 → `ended_undelivered`。
  6. 直近 `LOOP_REPEATS`(=4) 件の tool call が (tool, input, result) 完全一致 → `stalled`。
  7. status query（親/launcher から当該 agent への SendMessage）が読めない → `undetermined`。
  8. 最終 activity より新しく、かつ `stall_secs` より古い未応答 query がある → `stalled`。
  9. 最後の tool result（無ければ最初の entry）からの idle が `stall_secs` 以下 → `progressing`、
     超過 → `query_required`、message entry が 1 つも無い → `undetermined`。
  query の読み先は、top-level agent は session transcript、nested agent は launcher の transcript
  （同じ `subagents/` 内の `agent-<launcher>.jsonl`）と session transcript。
- **clean の定義** — `done` と `progressing` だけが clean。`report.clean` は agent が 1 件以上あり、全て
  clean のときだけ true。
- **durability** — check は観測を書き戻す: SubagentHandback 成功を見たら `delivered = true`、
  `ended_undelivered` で見た transcript の最終 assistant text を `harvested_final_text` に保存。
  後で transcript が消えても `ended_undelivered` と `final_text` を報告できる。
- **判定不能・IO 失敗の解決先（コードの実挙動）** — いずれも `clean = false`（終了コード 1）:
  store lock を取れない（`acquire_strict` 失敗）、`subagents.json` が無い（「何も記録されていない」）、
  読めない・壊れている（空 registry にはせず、上書きもしない）、session の record が無い、agent が 0 件、
  cwd を解決できない、書き戻し（save）の失敗（`error` に理由）。transcript の欠落/不読/不正は
  agent 単位で `undetermined`（not clean）。
- **既知の観察（未修正・コードは変更していない）** — query の読み先 transcript が *存在しない*
  （`Known(None)`）場合 `queries_in` は「query 0 件」（`Facts::default()`）として扱う。agent 自身の
  transcript 欠落は `undetermined` になるのと非対称で、親 transcript が消えると未応答 query による
  `stalled` 判定が起きない（その場合でも `progressing` になるのは idle が `stall_secs` 以内のときだけ）。
  また、`subagents.rs` 冒頭 docstring の規則 1 は「transcript 内の handback 成功 → done」を最上位に
  置くが、実装は transcript が parse できないと handback を評価せず `undetermined` にする（3. が先）。

## fleet 相関エラー検知 (violation signatures)

> **REVIEW-NEEDED**: コードから逆算 (2026-07-09 セッション)。人間レビュー前は正典としない。

**概要**: `violation.rs` は blastguard（破壊的コマンド拒否）/ propguard（PROP-* 失敗）/ specguard（spec drift
検出）/ mutategate（mutant kill 失敗）由来の gate 違反を、正規化した**署名（signature）**付きで記録する
append-only なレジストリである。同じ種類の失敗は、発生した task/session に依らず同じ署名に畳み込まれる。

**不変条件**:
- **正規化は純関数** — `normalize_signature(source, &RawViolation)` は `<source>:<discriminator>[:<discriminator2>]`
  形式の安定した文字列を返す純関数。大小文字・空白差は `norm`（trim + lowercase + space→`-`）で吸収し、
  同一失敗が表記ゆれで別署名に分裂しない。`ViolationSource::{Blastguard,Propguard,Specguard,Mutategate}`
  ごとに discriminator の由来フィールド（`rule_id`/`property_id`/`drift_kind`+`symbol`/`mutation_operator`）
  が異なるが、`RawViolation` 経由で単一の正規化関数に集約される。
- **時刻は注入される** — `detect_recurrence`/`systemic_issues` は `now: i64` を引数で受け取り、内部で
  wall-clock を読まない。ウィンドウ判定は `now - ev.ts > policy.window_secs`（未来イベント `ev.ts > now`
  も除外）。呼び出し側（`violation_cli::recurrence_report`）が `store::now()` を一度だけ読んで渡す。
- **systemic 昇格は「閾値到達 AND 複数 task/session に跨る」の両方が必要** — `detect_recurrence` の
  `is_systemic` は `occurrences >= policy.threshold && (distinct_tasks > 1 || distinct_sessions > 1)`。
  単一 task が同じ違反を何度リトライしても `distinct_tasks == 1 && distinct_sessions == 1` である限り
  systemic とはならない（ローカルなリトライループと fleet 規模の相関エラーを区別するための不変条件）。

**振る舞い**:
- **`record-violation --source --discriminator [--symbol] --task [--session] [--detail]`** —
  `parse_source` で source token をパースし、`violation_cli::record` が `RawViolation` を組み立てて
  `violation::build_event`（`normalize_signature` を内部で呼ぶ）で `ViolationEvent` を生成、
  `store::append_violation` で project-wide ledger へ追記する。`session` 省略時は `resolve_session_id`
  が `--session` → env `CLAUDE_CODE_SESSION_ID` → `pid-<pid>` の順で解決（`lease.rs` と同じパターン）。
  `{"recorded":true,"signature":...}` を標準出力に出す。
- **`violations [--json] [--threshold] [--window-secs]`** — `resolve_policy` で `RecurrencePolicy`
  （既定 `threshold=3`, `window_secs=86400`＝24h）を組み立て、`violation_cli::print_recurrence` が
  全署名の再帰統計（occurrences/distinct_tasks/distinct_sessions/first_seen/last_seen/is_systemic）を
  人間可読（`[SYSTEMIC]`/`[isolated]` マーカー付き）または JSON で表示する。
- **`escalations [--json] [--threshold] [--window-secs]`** — 同じ `recurrence_report` を計算した上で
  `is_systemic` な署名だけに絞り込んで表示する（`violation_cli::print_escalations`）。ウィンドウ内で
  同一署名が閾値回数以上、かつ複数の distinct task/session にまたがって再発したときに初めて
  ここへ現れる。

## canary 段階展開 (canary rollout)

> **REVIEW-NEEDED**: コードから逆算 (2026-07-09 セッション)。人間レビュー前は正典としない。

**概要**: `canary.rs` は `scripts/rollout-plugins.sh --canary` が使う段階的ロールアウトの決定論的コアである。
プラグイン集合をステージへ分割し、fleet 相関エラー検知（violation-rate）を健全性シグナルとして
`Proceed`/`Rollback` を判定し、ロールバック時に何を復元すべきかを計算する。3つとも純粋データ生成のみで、
実際の rollout・レジストリ書き換えは一切実行しない。

**不変条件**:
- **plan/health-gate/rollback-plan はすべて純関数** — `plan_stages_by_size`/`plan_stages_by_count`/
  `decide_from_count`/`evaluate_health_gate`/`compute_rollback_plan` はいずれも I/O・乱数・wall-clock を
  持たず、同一入力から同一出力を返す（テスト `stage_planning_is_deterministic`/
  `evaluate_health_gate_is_deterministic_under_injected_time`/`compute_rollback_plan_is_deterministic`
  で担保）。`stage_size`/`stage_count` に 0 を渡しても panic せず 1 に丸めて最も保守的なカナリア
  （1 プラグイン/ステージ）に縮退する。
- **health-gate の `now` は注入パラメータ** — `evaluate_health_gate`/`evaluate_health_gate_systemic`は
  `now: i64` を引数として受け取り、内部で wall-clock を読まない。item-B（violation.rs）と同じ
  ウィンドウ規約（`ev.ts <= now && now - ev.ts <= window_secs`、`violations_in_window`）を再利用する。
  CLI 層 (`canary_cli::gate`) のみが `now_override.unwrap_or_else(store::now)` で一度だけ現在時刻を
  読み、それ以降は明示引数として渡す。
- **rollback plan は「復元先を記述する純データ」であり、コア自身はロールバックを実行しない** —
  `compute_rollback_plan` は `PriorInstallState`（stage 適用前のレジストリ状態）と `CanaryTarget`
  （stage が実際に動かした先）を plugin 名で突き合わせ、`RollbackPlan`（`PluginRollbackTarget` の列。
  `prior_version`/`restore_install_path`/`canary_version`/`is_new` を含む）を返すだけで、ファイルシステムや
  `installed_plugins.json` には一切触れない。新規導入プラグイン（prior state が無い）は `is_new: true` と
  なり、復元先が無いことを明示する（`RollbackPlan::all_new`）。

**振る舞い**:
- **`canary-plan --plugins [--stage-size | --stage-count]`** — `parse_plugin_list` でカンマ/空白区切りを
  正規化した後、`stage_size` 指定があれば `plan_stages_by_size`、無く `stage_count` があれば
  `plan_stages_by_count`、両方省略なら `plan_stages_by_size(&list, 1)`（最も保守的な既定値）で
  `StagePlan` を組み立てて JSON 出力する。`stage_size` と `stage_count` が両方指定された場合は
  `stage_size` が優先される。
- **`canary-gate [--observed-violations] [--threshold] [--window-secs] [--systemic] [--now]`** —
  2つの入力モードを持つ。(1) `--observed-violations` 指定時は完全に純粋な経路で
  `decide_from_count` へ直接渡す。(2) 省略時は cwd の item-B violation レジストリ
  （`store::read_violations`）を読み、`--now` があればそれを、無ければ `store::now()` を `now` として
  `evaluate_health_gate`（`--systemic` 指定時は `evaluate_health_gate_systemic`。孤立した一過性ノイズを
  除き、systemic に昇格した署名の件数のみを閾値と比較する）で判定する。違反率が閾値を超えたら
  `GateDecision::Rollback`、以下なら `Proceed`。判定結果は JSON で出力され、`main.rs` は rollback 判定時
  `std::process::exit(3)` でシェル側に非ゼロ終了として伝える。
- **`canary-rollback-plan --stage-index --prior --canary-targets`** — `prior`/`canary-targets` に
  シェル側が `installed_plugins.json` から読んだ JSON 配列（`PriorInstallState`/`CanaryTarget`）を渡すと
  `compute_rollback_plan` を呼んで `RollbackPlan` を JSON 出力する。
- **実際のロールアウト実行は shell 側の opt-in フラグ経由** — `scripts/rollout-plugins.sh` は既定では
  `--canary` フラグ無しで従来通り動作し、`--canary`（+ `--canary-stage-size`/`--canary-threshold`）を
  明示的に渡したときのみ、上記3サブコマンドの出力を使って段階的ロールアウト・health-gate 判定・
  ロールバックを実際に実行する。つまり overwatch の Rust コアは計画・判定のみを行い、副作用
  （プラグインの実配布・レジストリ書き換え）は一切持たない。

## Continuous-Audit / 統合レビューサーフェス (review-queue)

> **REVIEW-NEEDED**: コードから逆算 (2026-07-10 セッション)。人間レビュー前は正典としない。

**概要**: 従来別々だった3つの観測ストリーム — (1) systemic な gate 違反、(2) canary の rollback
事象、(3) AI/敵対的レビューの CONFIRMED findings — を、`review_queue.rs` が **1本の時系列リスト**
（新しい順）に統合する。指摘の永続化は `review_finding.rs`、ラウンド収束メトリクスは `audit_round.rs`
が担う。3モジュールとも純粋データ＋純関数で、発見・反証という意味判断（LLM 駆動の finder→verifier）は
コアの外（`/continuous-audit` skill + `scripts/continuous-audit.sh`）にあり、ここは決定論の記録・集計・
統合表示だけを持つ。

**不変条件**:
- **`build_queue` は複数スライス上の純関数** — `review_queue::build_queue` は systemic 署名再発
  (`SignatureRecurrence`)・rollback 事象 (`RollbackEvent`)・AI findings (`ReviewFinding`)・condukt
  escalations (`ConduktEscalation`) を入力に取り、各行に `EntryKind` 判別子
  (`systemic`/`rollback`/`ai-finding`/`escalation`) を付けて `ts` 降順（**newest-first**）でマージする。
  I/O・wall-clock を持たない。
- **fail-soft（観測系の never-break-a-turn 不変）** — CLI シェル (`review_queue::run`) は各ストアを
  fail-soft に読む。いずれかのソースが欠落/空/破損でも、そのソースは何も寄与せず他のソースは表示され、
  コマンド全体はエラーにしない。AI findings ストア (`review_findings.jsonl`) が未生成のときは
  ai-finding 行が単に出ないだけ（graceful degrade）。
- **AI findings は永続 append-only ストリーム。ingestion 口は `record-finding` の一点** —
  `review_finding.rs` は overwatch のストレージ root 配下 `review_findings.jsonl` を定義する。書き込みは
  `overwatch record-finding` のみが行い、finding TEXT を持たない reviewgate のゲートログとは独立。
  review-queue は **finding-id で dedup** し、同一 id の再供給は重複行にならず最新状態へ畳まれる
  （`/continuous-audit` が毎ラウンド同じ id を再利用しても1行に収束する前提）。
- **finding の verdict は三値 (`AuditVerdict`: confirmed / refuted / unverified)** — 敵対的検証の結果は
  二値ではない。`unverified` は「立証も反証もできなかった＝判定不能」であり、**制限側の既定**である:
  パース不能な verdict 値は `unverified` に倒れ (silently confirmed にならず、行も捨てられない)、
  verdict キーの無い旧行だけが `confirmed` として読まれる (旧 ingestion 契約が CONFIRMED subset 専用
  だったため)。**新規記録では `--verdict` が必須**であり、省略は入力エラー (非0終了) になる —
  既定を置くと `unverified` が既定では決して発生せず、三値が実質二値になるため
  (ユーザー裁定 2026-07-21、backlog eda212a0)。`unverified` は
  review-queue に `[UNVERIFIED]` マークつきで残り続ける (pending 扱い: 対応済みにも棄却にもしない)。
  **`refuted` は witness 無しでは保存されない** (ユーザー裁定 2026-10-01、backlog 80a46e9f): 記録時に
  `review_finding::adjudicate` が、機械 probe の結果 (`--probe <file>`、JSON `{"result":"not_reproduced"|"reproduced"}`)
  と人間の sign-off (`--signed-off-by <name>`) で裁定する。`not_reproduced` の probe と sign-off の**両方**が
  揃った時だけ `refuted`、`reproduced` の probe は `confirmed`、それ以外 (probe 無し・読めない/パース不能・
  sign-off 無し) は `unverified` として保存する。`confirmed` / `unverified` は
  witness に関係なくそのまま保存される。
- **audit-round ledger は per-round メトリクスの append-only 記録** — `audit_round.rs` はラウンドごとに
  `{new_findings, confirmed, unverified, regression_tests_added}` を追記するだけで、finder/verifier は模さない。
  `unverified` は `confirmed` に畳み込まれない (`new_findings - confirmed` を「残りは refuted」と
  読ませないため)。
  ラウンド越しに読み戻すと収束シグナル（per-round new-findings が下降、closure-rate = 回帰テスト数 ÷
  confirmed）が得られる。emission は fail-soft。

**振る舞い**:
- **`overwatch review-queue [--json] [--since <ts>] [--limit <n>]`** — 統合リストを新しい順に表示し、
  `--json` では `kind` 判別子付きの JSON 配列になる。`--limit` で行数を絞る。
- **`overwatch record-finding --source <src> --verdict confirmed|refuted|unverified [--probe <file>] [--signed-off-by <name>] …`** — AI finding を1件
  `review_findings.jsonl` へ追記する（review-queue の ai-finding アームの唯一の書き込み経路）。
  `/continuous-audit` の CONFIRMED subset と UNVERIFIED subset がここへ流れる。`--verdict` は**必須**で、
  省略は入力エラー（記録する側が毎回判断を表明する）。未知の値は `unverified`（判定不能は制限側）。
- **`overwatch audit-round record --round <id> --target <csv> [--new-findings N] [--confirmed N]
  [--unverified N] [--regression-tests-added N]`** — 1ラウンドのメトリクスを収束 ledger へ追記する。`--round` は
  **任意の String 識別子**（round id。連番・日付・週番号いずれも可）で、`audit-round close --round <id>
  --tests <n>` が後から同じ id のラウンドの `regression_tests_added` を確定できる（closure feedback）。
- **`overwatch record-disposition` / `compact-findings` / `auto-approved`** — review-effectiveness の
  補助口: finding の disposition（FP/agreement/latency メトリクス）記録、resolved finding の非破壊
  ローテーション（review-queue の読み取りを open 項目に限定）、auto-approve 済み母集団の可視化。
- **`overwatch audit-metrics [--json] [--window <n>]`** — ledger を読み戻し、per-round new-findings 推移・
  closure-rate・`converging` フラグ（既定は末尾3ラウンドの下降判定）を印字する。`converging` は
  successive round が **同一スコープ** を再監査したときのみ意味を持つ（スコープを広げた round では
  new-findings 増加は退行ではない）。
  `converging` は **三値**（`yes` / `NO` / `unknown`）。window 内のラウンドが 2 本未満だと隣接ペアが
  無く趨勢が読めないので `unknown` を返す — 旧実装はここで `true`（「vacuously converging」）を
  返しており、これは判定不能を permissive へ写す CLAUDE.md 第3節そのものだった。しかも
  **ledger を壊すだけで到達できた**: `audit_rounds.jsonl` を truncate / corrupt / chmod 000 すると
  出荷済み 0.2.15 バイナリは `converging: false` → `true` を exit 0 で返した（実測）。
  現在は読み取り自体も三値で、**読めない ledger は「ラウンド 0 本」ではなくエラー**になる。
  残存ギャップ: レコード境界ちょうどでの truncate は妥当な短い ledger になるため内容だけでは
  検出できない（`crates/overwatch/tests/verdict_monotonicity.rs` の known-gap テストが固定）。
- **`overwatch undetermined-metrics [--json] [--window-days N]`** — `harness_core::undetermined` が
  書く「判定不能テレメトリ」stream を集計し、**ゲートが実際にどれだけ諦めているか**を crate 別・
  site（`file:line`）別に印字する（backlog 6d493e39）。第3節は「判定不能は制限側へ倒せ」と要求するが、
  **どれだけ倒れているかは誰も測っていなかった** — 正しくブロックする fleet と壊れている fleet を
  区別する手段が無い状態だった。
  - 集計キーは **site**。reason 文字列はパス・errno・exit code を含むためほぼ全て異なり、
    まとめるには正規化が必要になる。正規化は**本来別物の give-up を合流させて趨勢を捏造しうる**ので
    採らない。site は正確で、監査者が次に開く場所そのものである。
  - **読み取りは fail-closed**: ledger 不在は `Known(empty)`（「まだ誰も諦めていない」は実観測）だが、
    **読めない / パースできない ledger はエラー**（exit 1）であって 0 件レポートではない。部分集計を
    total として出すのは、この stream が測るべき量そのものを過小申告する行為である。
  - **0 は必ず sink 状態と併記する**。`0 件` と「そもそも記録されていない」は同じ `0` に見え、後者は
    good news として読まれる。`sink:` 行（`active (path)` / `SUPPRESSED (CARGO)` / `DISABLED` /
    `UNRESOLVABLE`）を counts より**前**に出すのはこのため。
  - per-process cap に当たった記録が window 内にあると total は **FLOOR** とラベルされる（真の件数は
    それ以上）。window から外れた件数も `excluded by window` として明示する（silent cap を作らない）。
  - 書き込み側は `Undetermined` の payload が private field の `Undet` なので、**記録を経由しない
    `Undetermined` の生成は compile error**（`crates/harness-core/tests/ui/verdict/forge_undetermined.rs`
    が E0603 で固定）。既存 `Undetermined` の転送は再記録しない（origin が既に1回数えている）。
- **rollback 事象の記録口** — `scripts/rollout-plugins.sh` の canary auto-rollback 時に
  `overwatch record-rollback` が `RollbackEvent` を追記する（fail-soft: 記録失敗はロールアウトを止めない）。

## C2 採掘器 (`overwatch mine`, want e5db3eb4)

`docs/DESIGN-client-delivery.md` C2: 「verdict ログ＋既存ログ（blocks.jsonl・donegate log・merge churn・gate_outcomes）から、誤検知候補（block → 人間の上書き）と見逃し候補（gate 通過 → fix/revert）を**ゲート・ルール単位に帰属**して抽出。」 実装は `src/mine.rs`（overwatch 0.2.149）。

- **CLI**: `overwatch mine --logs DIR --json`。`--logs` は必須（usage・blocks・gate state・churn の既定の置き場が 1 つに決まらないため、無ければ exit 2）。
- **入力**（DIR の下）: `usage/*.jsonl`（harness-core `usage_log` の verdict 行）、`blocks/blocks.jsonl`（`blocklog`。壊れていないかだけを見て、結合には使わない）、`gates/<gate>/log.jsonl`（`skip_consumed` = 人間の上書き）、`churn.jsonl`（`{session, kind: fix|revert, sha, ts}`）。
- **誤検知候補**: (gate, rule) の block / deny / ask の verdict の後に、同じ gate・同じ session の `skip_consumed` があるもの。**見逃し候補**: allow の verdict の後に、同じ session の churn（fix / revert）があるもの。
- **出力**: `status`（`ok` / `no_data` / `undetermined`）、`undetermined_lines`、`undetermined_sources`、`verdicts_seen`、`false_positive_candidates` / `missed_detection_candidates`（`{gate, rule_id, count}` を (gate, rule_id) 昇順。同じ入力なら byte 単位で同じ）、`unordered_overrides`、`unattributed_verdicts`。
- **終了コード**: 0 = ok、1 = no_data（verdict を 1 行も読めなかった。成功に見える 0 件にはしない）、2 = undetermined（読めないファイル・壊れた行・必須フィールドの欠け・未知の outcome・読めないディレクトリ。候補はそれでも出す）。
- **usage 行の選別**: `kind` が `gate` の行だけを verdict として読む。`kind` が別の値の行(gate 以外の usage 記録)は数えずに飛ばし、`kind` の無い行は判定不能として数える。`rule` の無い verdict は rule id `(no-rule)` に帰属させる。
- **session の突き合わせ**: usage 行は `usage_log::session_hash` を通した値、gate state のログは生の id を持つので、両方の形で照合する。
- **限界（この出力は判定ではなく advisory。gate・script の消費者は無い）**:
  - 実際の `skip_consumed` の書き手（`harness-core/src/gate/run.rs`）は `ts` を書かない。`ts` の無い上書きは順序を決められないので「後」とみなす。`unordered_overrides` は上書きの件数ではなく、同じ gate・session の verdict と `ts` の無い上書きが組になった回数を数える(その gate・session の verdict が無い上書きは数えない)。したがって**本番のログでは誤検知候補の数は上限値**であり、status は `ok` のままになる（review R46-1）。
  - session を持たない verdict は `verdicts_seen` と `unattributed_verdicts` に数えるが、status は `ok` のままになる。**すべての verdict が session を持たないときは `ok` で候補 0 件**になり、何も突き合わせられなかったことは `unattributed_verdicts` でしか分からない（review R46-2）。候補 0 件を「問題なし」と読まないこと。
  - `churn.jsonl` を書き出す仕組みはまだ無い（fugu-router の harvest の episode は session も gate も持たない）。書き出しは後続の作業である。

## 監査ログの検証と export (`overwatch audit`, want a14a2095 / B6)

`harness_core::audit` が書く案件単位の hash chain 監査ログ（`audit.jsonl`）を検査する。

- `overwatch audit verify (--dir D | --file F)`: `D` は `audit.jsonl` を含む scoped dir。exit 0 = intact（stdout に `intact`・件数・head hash）、exit 1 = 壊れている（`first bad seq: <n>` — n は先頭から数えた最初の不正行の位置。編集・中間削除・並べ替え・途中で切れた最終行）、exit 2 = 判定不能（`no audit log`〈不在・空〉・読めない・非 UTF-8・最終行以外の parse 不能行）。判定不能を intact にしない。
- `overwatch audit export (--dir D | --file F) --out OUT`: 先に verify し、intact のときだけ OUT に元と byte 同一の JSONL（`--dir` は全 segment を chain 順に連結した 1 本）を temp+rename で書いて exit 0。broken は exit 1、判定不能は exit 2、**記録済み append 失敗あり（exit 3）も**、いずれも OUT を作らない（欠落が既知の記録を完全な記録として提出させない）。
- **rotation（want c7db6dae, B6 ops）**: 追記は flock 下で live `audit.jsonl` が `HARNESS_AUDIT_MAX_BYTES`（既定 64 MiB。不正値・0 は既定に戻す）を**超えて**いたら `audit.<n>.jsonl`（n = 既存最大 + 1）へ rename してから追記する。新 live の先頭行は `seq` が連番で続き、`prev` = rotate した segment の最終行の sha256（64 個の 0 ではない）。rename 失敗は Err（何も書かず、genesis prev を作らない）。rename 後に落ちて live が空/不在なら、次の追記が最新 segment の最終行から続ける。`verify --dir` は `audit.1..n.jsonl`（数値順）→ `audit.jsonl` を 1 本の chain として検証し、件数は全 segment 合計。中間 segment の欠落は exit 1（`first bad seq` = 欠落直後の行の seq）。
- **append 失敗の surfacing（R49-3）**: scope が判明している追記失敗は `<usage dir>/audit-failures` に加え `<scope dir>/audit-failures`（JSON Lines、1 失敗 1 行）にも残る。`verify --dir` は N>0 なら `append failures: N` を出し、chain が intact なら **exit 3**（intact だが不完全。clean ではない）。broken は exit 1 のまま件数も出す。ファイル不在/空は影響なし、読めない（ディレクトリ等）は intact のとき exit 2。`--file` は失敗記録を見ない。
- 正準形（`harness_core::audit` の doc が正）: 各行は `seq,prev,hash,ts,tool,gate,outcome,rule,session` の順の compact JSON。`prev` = 直前行の exact bytes（改行除く）の sha256（先頭は 64 個の 0）、`hash` = `hash` を除いた本文の compact JSON の sha256。正準形でない行（空白差など）も broken。
- **既知の限界**: 末尾行の削除は chain 単独では検出できない（短くても自己整合する chain になる）。verify が出す head hash を外部（顧客への提出書面など）に anchor して照合する。
