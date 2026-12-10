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
  `LoadSample` を作る。`admission_limit` は低負荷（cpu/memory/io の PSI some avg10 がすべて 20 未満かつ MemAvailable >= 4GiB、全項目測定済み。ユーザー裁定 2026-12-10「負荷が低ければ上限無視でいい」、閾値は試行値）なら `u32::MAX`（上限なし）、それ以外は floor(min(cores/4, MemAvailable/2GiB) × (1 − max_psi/100))、
  最小 1、測定不能なら 1。
- `tool_gate`: `overload_reason`（過負荷判定）、`gate_decision`（ツールを問わず deny、理由に「再試行」）、
  `wait_for_headroom`（予算と hook timeout − 余裕の小さい方まで poll して待ち、下がらなければ deny）。
- `queue`: セッション横断 FIFO 待ち行列（state dir 配下 `queue/`、flock 排他）。過負荷 deny 時に
  session を enqueue し、負荷回復後は先頭だけを通す。TTL（既定 90 秒）失効と死んだ owner を回収。
  先頭が台帳満杯で deny されたら `enqueue_front` で先頭に戻す。空 key・壊れた状態は Err。
- `ledger`: subagent 台帳（全セッション共通）。`Agent`/`Task` だけが slot を消費する。sync 完了で解放、
  background は `agentId` に紐づけ `SubagentStop` で解放。boundary は回収処理（死んだ owner・
  TTL 失効の slot を除去）だけを走らせ、生きている slot（background を含む）は残す。
  **slot は台帳ではなく lock として扱い、実体を観測して判定する**（ユーザー裁定 2026-12-10
  「台帳をあてにせずprocessをみる。台帳ではなくlock扱いにする」「lockはあくまで起動中で、あとは
  processをみればいいはず」）。slot ごとに `session_dir`（payload の `transcript_path` から `.jsonl` を除いた
  もの）を記録し、回収のたびに次の順で判定する: (1) `owner_pid != 0` かつ死亡なら解放。
  (2) `session_dir/subagents/` の meta.json を探す（agent_id 既知なら `agent-<id>.meta.json`、不明なら
  走査して `toolUseId == slot.tool_use_id`）。`"finished": true` なら解放。(3) 該当 meta が無い
  （`subagents/` の ENOENT を含む）なら registered_at から 30 秒以内は生存、超えたら起動失敗として解放。
  (4) meta があり finished でなければ生存（TTL は適用しない）。(5) meta が壊れている・`subagents/` が
  読めないなら生存（制限側）。(6) `session_dir` の無い slot は従来どおり owner と TTL。
  観測事実: SubagentStop hook は `hook_cancelled` になることがあり、subagent は OS プロセスではない。
  したがって SubagentStop / PostToolUse による解放は早期解放の補助であり、それが来なくても枠は空く。
- `rustc_token`: `rustc-wrapper` 用のマシン全体の同時 rustc 数制限。**lock ファイルも abstract socket も使わず、
  `/proc` を走査して決める**（ユーザー裁定 2026-12-10「lockはあくまで起動中で、あとはprocessをみればいいはず」）。
  `may_run(proc_root, self_pid, limit) -> Determination<bool>`: 生きている `parallelguard rustc-wrapper`
  （自分を含む）を古い順（`/proc/<pid>/stat` の starttime、同じなら pid が小さい方が古い）に並べ、上位 limit 本に
  自分が入っていれば `Known(true)`。stat が読めない他の wrapper は古いとみなし、自分の stat が読めなければ自分を
  最も新しいとみなす。`/proc` が読めない、または wrapper か判定できない pid があり、先行 wrapper が limit 本に
  達したと確認できないときは `Undetermined`（待つ）。wrapper は起動から rustc の終了まで自身が `/proc` に
  見えているので別途 lock は要らず、SIGKILL 等の不正終了も `/proc` から消えて数から外れる。
  上限は env `PARALLELGUARD_RUSTC_TOKENS` か負荷由来の値（`PARALLELGUARD_RUSTC_TOKEN_MODE=procscan` は limit を 1 に固定）。
  `may_run` が `Known(true)` になるまで 200ms 間隔で poll する。`PARALLELGUARD_PROC_ROOT` は常に尊重する。
  すべての待ちは `PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS`（既定 600 秒）で打ち切り、rustc を起動せず exit 124 で終わる。
  rustc の stdio は cargo へそのまま流す。`other_wrappers_running` は limit=1 のときの `may_run` の逆。
**W2: rustc を build 用 cgroup scope に入れる（pg-w2, 2026-12-10）**
- `rustc-wrapper` は順番が来たら `<systemd-run> --user --scope --quiet --slice=parallelguard-build.slice
  -p MemoryHigh=<memory_high_bytes(MemTotal)> -- <rustc> <args>` で起動する（`scope` モジュール）。
  MemTotal は `$PARALLELGUARD_PROC_ROOT/meminfo`（無いときだけ実機 `/proc/meminfo`）。終了コードは透過、stdio は継承。
- `PARALLELGUARD_SYSTEMD_RUN` は systemd-run のパス（既定は PATH 上の `systemd-run`）。`off` は scope を使わず
  直接起動（probe もしない・縮退ではない）。
- 起動前に `systemd-run --user --scope --quiet -- true` で probe する（成功は state dir の `systemd-run-probe` に
  60 秒キャッシュ。読めない・壊れている・期限切れ・別パスなら probe し直す）。probe 失敗・systemd-run が無い/exec
  できない・MemTotal が読めない場合は **limit=1 に縮退**して scope なしで直接起動し、stderr に
  「systemd-run」と「縮退」を含む理由を 1 行出す（制限なし並列にはしない）。probe 成功後の本起動の非 0 は rustc の
  終了コードとして透過する。
- `boundary` が SessionStart を受けたとき `$PARALLELGUARD_SHIM_DIR/rustc-wrapper`（既定 `$HOME/.parallelguard/bin`）
  を native バイナリ `<CLAUDE_PLUGIN_ROOT>/bin/parallelguard-<os>-<arch>`（launcher と同じ命名）への **symlink**
  （tmp symlink→rename で原子的。旧 sh スクリプト shim も置換）に書き直す。sh を経由しないのは、dash が名前に `-` を含む
  環境変数（`CARGO_BIN_EXE_precommit-audit` 等）を exec 先へ渡さず rustc で失われるため。バイナリは argv[0] の basename が
  `rustc-wrapper` のとき rustc-wrapper として動く（argv[1..] が rustc と引数）。他 wrapper の数え上げ（`/proc/*/cmdline`）は
  この新形（argv[0] basename = `rustc-wrapper`）と旧形（`parallelguard rustc-wrapper ...`。argv[0] basename は `parallelguard` または launcher が exec する `parallelguard-<os>-<arch>`）の両方を wrapper と認識する。
  native バイナリが無いときは shim を書かず events.jsonl に「shim」を残す。SessionStart 以外では書かない。
  失敗しても exit 0 で events.jsonl に「shim」を残す。
- `parallelguard cargo-setup`: `$CARGO_HOME/config.toml`（既定 `~/.cargo`）の `[build] rustc-wrapper` に shim の
  絶対パスを設定する（toml_edit、他の内容は保持）。同じ値なら冪等に 0。別の rustc-wrapper・壊れた TOML・`[build]`
  がテーブルでない場合は非 0 で拒否しファイルは不変。
- `cgroup`: build scope の freeze/thaw 判定（ヒステリシス、測定不能時は thawed→Freeze・frozen→Hold）、
  `memory.high` の書き込み（既存ファイルのみ、無ければ Err）、frozen scope の列挙。
- `escalation`: 持続的な高負荷の判定（窓・最小サンプル数・カバレッジ）、kill 対象の選択
  （build scope 優先、次に Claude セッション）、kill 前の退避ノート書き込み。ノートが書けなければ kill しない。
- `protection`: `--protects` が返す保護宣言の文面。

## W3 監視プロセスとディスク起因の過負荷フロー（W3a 実装済み: 純粋ロジックと状態ファイルのみ / 配線・実 Actuator は未実装）

ユーザー裁定 2026-12-10:
- 「cpuとmemoryがあいているならdiskだと思うので、確認した上で対応フローをいれる。その場合に動いてるものを全部止めていい」
- 「監視そのものはagentの規定に数えなくてもいい」

**実装済み（W3a）**: `src/monitor.rs` に、選出（`try_become_leader`: `monitor.lock` の `File::try_lock`。`WouldBlock`＝他者が保持で `Known(None)`、開けない・その他のロック失敗は `Undetermined`）、発火/再開の状態機械（`DiskTracker`）、分類（`classify`）、容量判定（`space_low`）、停止対象選択（`select_stop_targets`）、停止記録（`StoppedSet`: `stopped.json`、読めない・壊れているは `Undetermined`、保存は tmp+rename）、対応の実行（`respond_disk`: ノートが書けなければ何も止めない）、再開（`resume_all`: 逆順。pid は starttime 照合し、不存在・不一致は `gone` として除く。pid を確認できない場合は `failed` として set に残す）を持つ。`Actuator` は trait で、**実 Actuator（SIGSTOP/SIGCONT/cgroup freeze）、`/proc` や PSI の採取、`main.rs` への配線は未実装（W3b）**。したがって現状この節のフローは稼働していない。

監視プロセスは、ロックで選ばれたマシン全体の singleton として動く。保持者が死んだら、別のセッションが引き継ぐ。subagent 台帳の枠は消費しない。

### ディスク起因の判定（確認）
1. **発火条件**
   - IO PSI some avg10 が 60 以上。
   - かつ cpu と memory の PSI avg10 がともに 20 未満。
   - この状態が連続 3 サンプル続く。
2. **診断**: 次の差分を、サンプル間隔で 2 回測る。
   - `/proc/diskstats`（デバイスごとの in-flight と weighted ms）
   - `/proc/vmstat` の pswpin/pswpout
   - `/proc/<pid>/io` の read_bytes / write_bytes（上位のプロセス）
   - `/` と `/mnt/c` の空き容量（`statvfs`）
3. **分類**
   - swap の in/out が増えている → memory 起因。既存の memory フロー（freeze → kill）に渡す。
   - それ以外 → disk 起因。C: の空きが少なければ、ノートに「容量逼迫」と記録する。
4. **判定不能**（読めない・パースできない）は disk 起因として扱う。制限側に倒す。

### 対応（disk 起因）
1. 診断ノートを書く。内容は、上の測定値と、止める対象の一覧。ノートが書けなければ何も止めない。escalation と同じ規則。
2. 動いているものを止める（再開できる停止）。
   - build scope をすべて cgroup freeze する。
   - IO 上位のプロセスに SIGSTOP を送る。claude 本体、init、systemd、tmux、sshd、監視プロセス自身は除く（comm の大文字小文字を区別しない前置一致。同じ pid は 1 回だけ）。
3. IO PSI avg10 が 20 未満の状態が連続 3 サンプル続いたら、止めた順と逆順に再開する（thaw / SIGCONT）。
4. 止めた対象は状態ファイルに記録し、監視プロセスが引き継がれても再開できるようにする。
5. kill はしない。kill は既存の escalation の条件（PSI 90 以上が 120 秒）に限る。

### 観測（2026-12-10 13:22、このマシン）
- C: は 461G 中 34G が空き（93%）。
- sdd（`/` の vhdx）の weighted_ms は 1.7e9。
- swap の累計は pswpout 613666 / pswpin 112269。
- 13:00 頃、CPU と memory の PSI がほぼ 0 のまま、IO PSI の some/full が 50〜75 で張り付いていた。
