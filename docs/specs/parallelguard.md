# parallelguard 仕様

マシン全体の負荷（PSI / MemAvailable）に基づいて、Claude Code のツール実行・subagent 起動・
rustc 並列数を制限する GATE クレート。負荷はセッションに関係なくマシンで共通なので、
状態（台帳・待ち行列・トークン）はすべてセッション横断で共有する。

裁定: ユーザー裁定 2026-12-10（Bash 本数プールを廃止し、負荷ベースへ再設計・unpark）。
閾値: 全ツール deny = PSI some avg10 >= 60 または MemAvailable < 1GiB。
build freeze = memory PSI >= 60 で freeze、< 20 で thaw。kill = PSI >= 90 が 120 秒継続（6 サンプル以上）。
`memory.high` = MemTotal の 3/4。

## 不変条件（fail-closed）

- 測れない負荷（PSI ファイル欠落・パース不能・NaN、MemAvailable 不明）は過負荷として扱う。
- 台帳・待ち行列の IO 失敗、壊れた状態ファイル、payload パース不能、`tool_name` / `session_id` 欠落は deny。
- 空集合を「問題なし」と読まない（読めない台帳は空き枠ではない）。

## module 責務

- `main`: CLI 入口。`gate`（PreToolUse 全ツール）/ `post`（PostToolUse Agent|Task）/
  `subagent-stop` / `boundary`（SessionStart・UserPromptSubmit・Stop）/ `status` / `rustc-wrapper` /
  `--protects`。`gate` の panic は deny。owner pid は `/proc/<pid>/stat` を親へ辿り最初の `claude`、無ければ 0。
- `lib`: 下記モジュールを pub で公開する（テストと再利用のため）。
- `load`: `/proc/pressure/{cpu,memory,io}` と `/proc/meminfo` を `harness_core::boundary` 経由で読み
  `LoadSample` を作る。`admission_limit` = floor(min(cores/4, MemAvailable/2GiB) × (1 − max_psi/100))、
  最小 1、測定不能なら 1。
- `tool_gate`: `overload_reason`（過負荷判定）、`gate_decision`（ツールを問わず deny、理由に「再試行」）、
  `wait_for_headroom`（予算と hook timeout − 余裕の小さい方まで poll して待ち、下がらなければ deny）。
- `queue`: セッション横断 FIFO 待ち行列（state dir 配下 `queue/`、flock 排他）。過負荷 deny 時に
  session を enqueue し、負荷回復後は先頭だけを通す。TTL（既定 90 秒）失効と死んだ owner を回収。
  先頭が台帳満杯で deny されたら `enqueue_front` で先頭に戻す。空 key・壊れた状態は Err。
- `ledger`: subagent 台帳（全セッション共通）。`Agent`/`Task` だけが slot を消費する。sync 完了で解放、
  background は `agentId` に紐づけ `SubagentStop` で解放。boundary は回収処理（死んだ owner・
  TTL 失効の slot を除去）だけを走らせ、生きている slot（background を含む）は残す。
- `rustc_token`: `rustc-wrapper` 用のマシン全体トークン（flock / abstract unix socket）。
  上限は env `PARALLELGUARD_RUSTC_TOKENS` か負荷由来の値。rustc の stdio は cargo へそのまま流す。
- `cgroup`: build scope の freeze/thaw 判定（ヒステリシス、測定不能時は thawed→Freeze・frozen→Hold）、
  `memory.high` の書き込み（既存ファイルのみ、無ければ Err）、frozen scope の列挙。
- `escalation`: 持続的な高負荷の判定（窓・最小サンプル数・カバレッジ）、kill 対象の選択
  （build scope 優先、次に Claude セッション）、kill 前の退避ノート書き込み。ノートが書けなければ kill しない。
- `protection`: `--protects` が返す保護宣言の文面。
