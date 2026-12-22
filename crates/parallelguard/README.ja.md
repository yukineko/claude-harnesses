Claude Code の tool 呼び出しを、**マシンの負荷**（PSI・MemAvailable）で止める gate と、
全セッション共通の subagent 台帳。散文ではなく **binary が測って判定する**。

2026-12-10 のユーザー裁定（`parallelguard-load-redesign`）で、旧来の「セッションごとの
Bash 3 本 / subagent 3 本」の in-flight 数プールは**廃止**した（`acquire` / `release` / `reset`
サブコマンドは存在しない）。Bash は数えない。

## 過負荷の定義

次のどれかで過負荷:

* `/proc/pressure/{cpu,memory,io}` の `some avg10` のどれかが **60.0 以上**
* `/proc/meminfo` の `MemAvailable` が **1048576 KiB（1 GiB）未満**

測れない（ファイルが無い・パース不能・NaN・負値）は**過負荷**として扱う（判定不能は制限側）。

## hook 配線

```
PreToolUse                          -> parallelguard gate            main の Task・Agent と subagent 内のツールだけ負荷を待って deny / Task・Agent は台帳の slot も取る
PostToolUse(Agent|Task)              -> parallelguard post            slot を結びつけ（background）/ 返す（foreground）
SubagentStop                         -> parallelguard subagent-stop   その agent の slot を返す
SessionStart|UserPromptSubmit|Stop   -> parallelguard boundary        死んだ持ち主・期限切れ slot の回収だけ
```

### `gate`（PreToolUse）

負荷（過負荷・測定不能）で止めるのは次の 2 つだけ（ユーザー裁定 2026-12-22）。

- main セッションの `Task` / `Agent`（新規 subagent の起動）。下の FIFO 待ち行列と台帳 slot に従う。
- subagent 内の全ツール呼び出し（subagent 内のツールは Bash / Read / Edit / TaskStop なども、過負荷の間は一時停止して deny する。
  理由にはタスクを放棄せず同じ操作をそのまま再試行する旨を入れる。Agent / Task 以外は列にも台帳にも触れない）。

main セッションの `Task` / `Agent` 以外のツール（Bash・Read・TaskStop など）は負荷で止めない。待たず、deny せず、
列にも台帳にも触れず素通しする（負荷軽減の prompt・操作が必ず通るための必須条件）。boundary フック
（UserPromptSubmit / Stop / SessionStart）は台帳ロックを 1 回だけ試し、取れなければ回収を見送って exit 0 で返す。

1. stdin の payload を解釈する（壊れている・`tool_name` が無い → deny）。
2. 負荷を測り、過負荷なら最大 `PARALLELGUARD_WAIT_BUDGET_MS`（既定 5000 ms、250 ms 刻みで再測定。
   hook timeout 10 s から余白を引いた範囲に丸める）待つ。下がらなければ「再試行してください」付きで deny。
3. `Task` / `Agent` だけが台帳を消費する。slot 数の上限は測定した負荷から動的に決まる
   （`src/load.rs` の `admission_limit`。低負荷〈PSI が全て 20 未満かつ MemAvailable 4GiB 以上、試行値〉なら上限なし、それ以外は常に 1 以上）。全セッション共通なので、別セッションの
   subagent も同じ枠を使う。`tool_use_id` が無い subagent 起動は deny。
   slot は台帳ではなく **lock** として扱い、実体を観測して判定する（ユーザー裁定 2026-12-10
   「台帳をあてにせずprocessをみる。台帳ではなくlock扱いにする」「lockはあくまで起動中で、あとは
   processをみればいいはず」）。slot ごとに `session_dir`（payload の `transcript_path` から `.jsonl` を
   除いたもの）を記録し、回収のたびに (1) owner 死亡なら解放、(2) `session_dir/subagents/` の meta.json
   （agent_id 既知なら `agent-<id>.meta.json`、不明なら `toolUseId` 走査）が `"finished": true` なら解放、
   (3) 該当 meta が無ければ登録から 30 秒以内は生存・超えたら解放、(4) meta があり finished でなければ
   生存（TTL なし）、(5) meta 破損・`subagents/` 読めずは生存（制限側）、(6) `session_dir` の無い slot は
   従来どおり owner と TTL。観測事実: SubagentStop は `hook_cancelled` になることがあり、subagent は
   OS プロセスではない。SubagentStop / PostToolUse の解放は補助である。
4. **セッション横断 FIFO 待ち行列**（`src/queue.rs`、状態は `$STATE_DIR/queue/queue.json`、key は `session_id`）。
   過負荷で deny するときは、そのセッションを列の末尾に並べてから deny する（理由に「順番待ち」「再試行」、
   前に並ぶ人数つき）。負荷が戻ったあとは、列が空なら従来どおり、先頭なら ticket を外して従来どおり通し、
   それ以外（列にいない session も末尾に並べて）は平常負荷でも「前に N 人」「順番待ち」で deny する（追い越さない）。
   ticket は `last_seen` から 90 秒（再試行のたびに更新）か、
   持ち主プロセスの死亡で回収する。放置された ticket が列を止めるのは 1 件あたり最大 90 秒（k 件なら k×90 秒）。先頭で ticket を外したあとに台帳が満杯などで deny になった場合は、
   順番を失わないよう**先頭へ**戻す（`Queue::enqueue_front`）。`session_id` が無い・列の IO/破損/lock 失敗は
   deny（空列＝通過とは読まない。破損は自動で捨てず `queue.json` の手動削除で復旧）。
5. 台帳の IO・lock 失敗、gate 自体の panic、stdout へ deny を書けない場合（exit 2 + stderr）、
   そのプラットフォームのビルドが無い場合（launcher が deny）は、すべて deny に倒す。

### `post` / `subagent-stop` / `boundary`

PostToolUse / SubagentStop / ターン境界には permission channel が無いので、失敗は stderr と
`events.jsonl` に残して **exit 0** で終わる（slot が残るのは制限側）。

* `post`: `tool_response.status == "async_launched"` または `isAsync == true` なら
  `agentId` に slot を結びつける（background subagent）。それ以外は slot を返す。
* `subagent-stop`: payload の `agent_id` に結びついた slot を返す。
* `boundary`: 死んだ持ち主・TTL（6 時間）切れの slot を回収するだけ。生きている slot は
  自セッションのものも他セッションのものも消さない。background subagent は `SubagentStop`
  まで slot を保持する。

owner は hook プロセスから親を辿って最初の `claude` プロセス（`/proc/<pid>/stat` の comm）。
見つからなければ 0（生存扱い。TTL で回収される）。

## 状態と test 用の seam（環境変数）

| 変数 | 意味 |
|---|---|
| `PARALLELGUARD_STATE_DIR` | 状態ディレクトリ（絶対パス。既定 `$HOME/.parallelguard/state`）。台帳は `subagents/` |
| `PARALLELGUARD_PROC_ROOT` | `/proc` の代わりに読むルート |
| `PARALLELGUARD_CORES` | コア数（パース不能なら測定不能 = 上限 1） |
| `PARALLELGUARD_WAIT_BUDGET_MS` | 過負荷時に待つ上限（既定 5000） |

```sh
parallelguard status       # 現在の負荷サンプル・subagent 上限・台帳の生存 slot 数（読めなければ UNKNOWN）
parallelguard --protects   # PROTECTS / AGAINST / GROUNDS の保護宣言を表示
```

`rustc-wrapper` サブコマンド（cargo の `build.rustc-wrapper`）は、マシン全体の同時 rustc 数を
`/proc` 走査で抑える（待つだけで deny しない。**lock ファイルも socket も使わない**）。生きている
`parallelguard rustc-wrapper`（自分を含む）を古い順（starttime、同値は pid が小さい方が古い）に並べ、
上位 N 本に自分が入るまで 200ms 間隔で待つ。wrapper は rustc の終了まで自身が `/proc` に見えているので
別途 lock は要らず、SIGKILL 等で死んだプロセスは `/proc` から消えて自動で数から外れる
（ユーザー裁定 2026-12-10「lockはあくまで起動中で、あとはprocessをみればいいはず」）。
走査できない・cmdline が読めない・古さ不明は「先行 wrapper がいる」側に倒して待つ（待機者同士の相互待ちは
古さの全順序で回避）。N は `PARALLELGUARD_RUSTC_TOKENS` か負荷由来の値。すべての待ちには上限があり
（既定 600 秒、`PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS` で上書き。正の整数でない値は既定）、到達したら rustc を
起動せず stderr に「parallelguard: rustc-wrapper が N 秒待っても先行 wrapper が終わらない」と出して
非 0（124）で終了する。`PARALLELGUARD_RUSTC_TOKEN_MODE=procscan` は N を 1 に固定する
（`PARALLELGUARD_PROC_ROOT` は常に尊重され、走査 root を差し替えられる）。

### scope と shim（W2）

rustc は順番が来たら `systemd-run --user --scope --quiet --slice=parallelguard-build.slice -p MemoryHigh=<MemTotal の 3/4> --
<rustc> <args>` で build 用 cgroup に入れて起動する（`PARALLELGUARD_SYSTEMD_RUN` でパス指定、`off` で scope なし）。
起動前に `systemd-run --user --scope --quiet -- true` で probe し（成功は state dir に 60 秒キャッシュ）、使えなければ
**limit=1 に縮退**して scope なしで走らせ、stderr に「systemd-run」と「縮退」を含む理由を出す。probe 後の rustc
失敗は終了コードのまま透過する。

SessionStart の `boundary` は安定パスの shim `$PARALLELGUARD_SHIM_DIR/rustc-wrapper`（既定 `~/.parallelguard/bin`）を
現在の plugin の native バイナリ `bin/parallelguard-<os>-<arch>` への symlink として書き直す（sh を経由しない: dash は名前に `-` を含む環境変数を落とすため。argv[0] が `rustc-wrapper` で起動されたバイナリは wrapper として動く。native が無ければ shim は書かない。失敗しても exit 0、events.jsonl に「shim」で記録）。
`parallelguard cargo-setup` は `$CARGO_HOME/config.toml` の `[build] rustc-wrapper` にその shim を設定する（他の内容は
保持、同値なら冪等、別の wrapper・壊れた TOML は非 0 で拒否してファイル不変）。

enablement は `scripts/parked-plugins.json` の裁定により parked のまま（配線を入れても、
`~/.claude/settings.json` で有効化されるまで hook は発火しない）。

## 閾値の設定ファイル（`config.toml`）

9 つの閾値は、rebuild も再起動もなしに変えられる。ファイルは
`$HOME/.parallelguard/config.toml`（空でない絶対パスの `PARALLELGUARD_CONFIG` で上書き）。
平坦な TOML キー。hook 呼び出しごと・monitor の tick ごとに読み直す。ファイルが無ければ
全キー既定値（従来の定数）。

| キー | 単位 | 最小 | 最大 | 既定 |
|---|---|---|---|---|
| `psi_deny_at` | % | 25.0 | 80.0 | 60.0 |
| `mem_available_min_kib` | KiB | 524288 | 16777216 | 1048576 |
| `cores_per_agent` | cores | 2 | 16 | 4 |
| `kib_per_agent` | KiB | 1048576 | 16777216 | 2097152 |
| `low_load_psi_below` | % | 1.0 | 50.0 | 20.0 |
| `low_load_mem_available_min_kib` | KiB | 2097152 | 67108864 | 4194304 |
| `trigger_io` | % | 25.0 | 80.0 | 60.0 |
| `calm_below` | % | 1.0 | 50.0 | 20.0 |
| `consecutive` | samples | 1 | 20 | 3 |

関係: `low_load_psi_below` < `psi_deny_at`、`calm_below` < `trigger_io`。範囲外は拒否する
（clamp しない）。kill の閾値・`memory.high`・freeze の閾値・既存の環境変数は対象外。

CLI（モデルは 1 コマンドで閾値を変える）:

```
parallelguard config set <key> <value>
parallelguard config get <key>
parallelguard config reset <key>|--all
parallelguard config show
parallelguard config --help
```

* `config show` は全キーの実効値と出所（`default` / `config`）を出す。既定より緩いキーは
  `config show` と `status` に `LOOSENED <key>` と出る。
* 履歴: `config set` / `config reset` のたびに 1 行の JSON（`time`・`key`・`old`・`new`・
  `session_id`）を config と同じディレクトリの `config-history.jsonl` へ追記する。追記できなければ
  `config set` は失敗し、ファイルは変わらない。`config reset` は復元を実行し、history の失敗を
  stderr に報告する。
* fail-closed: config が読めない・parse できない・未知のキー・型違い・不正な値のとき、`gate` は
  既定値へ戻さず、全ての呼び出しを即 `config: ERROR <原因>` で deny する。`status` と `config show`
  も `config: ERROR <原因>` を出し、admission の上限は 1。通る Bash は、この binary を絶対パスで
  実行し第 2 語が `config` の単純コマンド 1 つだけ（例 `<gate binary> config reset --all`）。
  deny の文言に修復コマンドが逐語で出る。monitor と rustc wrapper は config が壊れている間
  既定値で動く。
