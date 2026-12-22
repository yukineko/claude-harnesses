# session-master

同じ git repo で複数の Claude Code セッションが動くとき、**1 つを master に定め、他を member にする**
プラグイン。push・rollout（`scripts/rollout-plugins.sh`）・relay の裁定は master
だけが行い（main への `git merge` は member が自分で行う。裁定 2026-12-15「pushはmasterのみ、mergeは各sessionでやる」。ただし master の queue に push が in_progress の間だけ Deny して queue に積む）、member の依頼は master の queue に積まれて直列に処理される。member 同士の relay
（SendMessage）は禁止する。

## 設計

- **グループ** = git common dir が同じセッション（worktree が違っても同じグループ）。
  cwd から上に `.git` を探し、ファイルなら `gitdir:` → `commondir` を辿る（git subprocess は使わない）。
  canonicalize した common dir の sha256 先頭 16 hex が group key。
- **状態**: `$SESSION_MASTER_HOME/groups/<key>/state.json`（既定 `~/.session-master`、repo 外）。
  同ディレクトリの `lock` に排他 flock（最大約 3 秒待つ）を取り、tmp + rename で atomic に書く。
- **選出**: master が heartbeat TTL（既定 900 秒、[30, 86400] に clamp）を超えたら、最古の live
  member が昇格する。heartbeat が未来（60 秒超）・欠落のセッションは生死が**判定不能**で、
  そのとき昇格しない（候補より古い判定不能セッションが居る場合も昇格しない）。
  役割の唯一の根拠は state.json の `master` フィールド。
  各 touch で所有 Claude プロセスの pid（`ps` で祖先を辿る）を `Session.pid` に記録し、記録があれば
  **プロセスの生死が優先**する（生存なら heartbeat が古くても Alive = 待機中の master は降格しない、
  死亡なら Dead）。生死の問い合わせ自体が判定不能なら Alive とは見なさず heartbeat 規則へ戻る。
  pid 未記録も従来の heartbeat 規則。pid と同時にそのプロセスの起動時刻を `Session.pid_start`
  （unix 秒、`ps -o etime=` から算出）に記録し、生存 pid でも現在の起動時刻が記録と 5 秒超ずれていれば
  pid 再利用として Dead。起動時刻を読めないときは heartbeat 規則へ戻り（Alive を捏造しない）。
  残余リスク: `pid_start` が無い記録（このフィールド導入前、または touch 時に起動時刻を読めなかった）は
  pid のみで判定されるため、pid 再利用で死んだセッションが Alive に見えうる（次の生きた touch で上書きされる）。
- **queue**: `request` で pending に積み（同一 requester/kind/command/cwd の未完了は dedupe）、
  master が `next` で 1 件ずつ in_progress にし、`complete` で done/failed にする。
  in_progress は同時に最大 1 件。結果は `results` / 次の prompt で依頼元に届く。
- **Bash 検出**（`src/detect.rs`）: brush-parser 0.4.0 の AST で判定する。文字列・コメント・
  heredoc の data は実行コードとして扱わない。wrapper（前置代入・env・command・exec・builtin・
  nohup・nice・time・timeout・sudo・xargs）を剥がし、`$(...)`・バッククォート・プロセス置換・
  `sh -c`・`eval`・shell に渡る heredoc・関数本体・複合コマンドを再帰で読む（深さ上限 8）。
  `git merge`（`--continue` / `--no-ff` / `-m` を含む）は、対象 tree（cwd・`-C`・`cd`・`--git-dir`/`--work-tree`）の
  HEAD が main の場合、member でも **許可**する（2026-12-15 最終裁定「pushはmasterのみ、mergeは各sessionでやる」。
  2026-12-13 の Deny を置換）。例外: master の queue に kind=push・status=in_progress の item がある間だけ
  Deny し kind=merge で queue に積む（pending の push は止めない。「push 準備中」の定義は AI 判断・可逆）。
  queue を読めない / parse できない / 対象が判定不能なら Deny（積まない。b770b76d）。許可は plain `git`
  の `merge` のみで、`pull`/`reset`/`update-ref`/`branch -f`・`hub merge`・`git-merge`・`gh pr merge` は従来どおり master 専用。
  push / rollout は master 専用のまま。
  `condukt worktree merge` は判定対象外。`gh pr merge` 等の GitHub 側 merge は従来どおり master 専用。
  `git send-pack` / `git http-push` は push 扱い、`ssh host <command>` のリモートコマンドも再帰で読む。
  git の subcommand 位置が非 literal（`git $X`・`git "$@"`）なら、文字列に push 等が無くても判定不能。
  判定不能は member に Deny する（fail-closed）が **master の queue には積まない**（0.1.38、backlog b770b76d。
  master 専用と確定した push / rollout / merge だけが積まれる）。Deny 理由に「積んでいない」と
  分割・自 worktree 実行・`session-master request` の案内を出す。
  0.1.4 から、判定不能は**本文に push 等の文字列があるかどうかに依存しない**。command 名・
  `eval` / `sh -c` / `ssh` リモート / `find -exec` / `source` / shell の script 引数が非 literal
  （変数・置換・glob）なら判定不能。git の未知の subcommand（alias の可能性）・`-c alias.*` も
  判定不能。shell は sh/bash/zsh/dash/ksh/mksh/fish/csh/tcsh/ash を扱い、`sh < file` の
  stdin script も名前で判定する。`--git-dir` / `GIT_DIR=` を伴う HEAD を動かす git 操作は
  その git dir の `HEAD` で判定する。main を動かす操作として pull/reset/cherry-pick/
  revert/rebase/am（HEAD が main のとき）、`fetch <src>:main`、`update-ref refs/heads/main`、
  `branch -f/-m/-d main` を merge 扱いにする。
  未知のプログラムは、引数に git/gh/condukt/ssh/eval/shell/`session-master`/`rollout-plugins`
  が現れたら wrapper の可能性があるので判定不能（`setsid git push`・`xcrun git push` 等）。
  member の `session-master` 呼び出しのうち、master 専用 subcommand・他人の `--session`・
  `CLAUDE_CODE_SESSION_ID` の代入を伴うものは Deny（queue には積まない。暫定の扱い 6 を参照）。
- **SendMessage**（`src/relay.rs`）: master からは allow。`main` 宛て（subagent → 自 session）は allow。
  宛先が登録済みセッションの name / id（8 文字以上の prefix 可）なら、それが master のときだけ allow、
  member なら Deny。自 session の transcript に現れる subagent（agentId / Agent・Task tool_use の name）
  なら allow。それ以外は Deny。
  **repo の外**（cwd のどの祖先にも `.git` が無い）から送るときは、自セッションの subagent と確かめられないときは Deny、
  確かめられたときだけ Allow（`main` 宛て、または宛先が自セッションの transcript〈ファイル名が `<session_id>.jsonl`〉の
  `type=user` 行のトップレベル `toolUseResult.agentId` と完全一致し、その tool_result が Agent / Task の tool_use を指すとき）。
  input.name・tool_use の input 内の agentId・本文・別セッションの transcript は根拠にならない。
  `.git` が読めない・gitfile 破損・state / lock 失敗は repo の外ではなく判定不能で、従来どおり Deny
  （reason に「判定不能」と原因を書く）。
- **受信側**（`session-master hook prompt`、UserPromptSubmit。裁定 2026-12-13「session 間メッセージは
  master とだけ」）: member の prompt に `<cross-session-message from="X">` があるとき、X が登録名 /
  id / 8 文字以上の id prefix で現 master に解決できなければ `{"decision":"block","reason":...}`。
  解決できない送信元・`from` を読めない envelope・状態を読めない場合も block（判定不能は制限側）。
  master の受信は block しない。envelope の無い prompt は従来どおり additionalContext のみ。
  **未観測**: Claude Code の `from` 値 / ListAgents の名前と `session-master name` の登録名が
  一致するかはこのリポジトリから観測できていない。一致しなければ master からの正規メッセージも
  「未知の送信元」として block される（制限側の失敗）。実機で対応を観測するまで未検証。

## fail-closed の扱い

判定不能は **clean に潰さず、必ず制限側（Deny）に解決する**。

| 判定不能の原因 | 結果 |
|---|---|
| payload を読めない・parse できない | Deny |
| repo が見つからない・`.git` が読めない・canonicalize 失敗 | master 専用操作なら Deny（「判定不能」と原因を reason に書く）。SendMessage は、cwd の祖先に `.git` が無い（repo の外）ときだけ `main` 宛てと自セッションの subagent 宛てなら Allow、それ以外と `.git` が読めない・gitfile 破損は Deny |
| state.json の読み書き失敗・lock 取得失敗 | 同上 |
| `SESSION_MASTER_NOW` が不正 | 同上（CLI は exit 2） |
| 構文解析に失敗・command 名や `-c`/`eval` 引数が非 literal・深さ上限超過・git の未知 subcommand・未知プログラムの引数に git 等 | 本文の文字列に関係なく master 専用扱い（kind `other` で queue へ） |
| merge 対象の HEAD が読めない・同じ program に cd/pushd/popd/checkout/switch | master 専用扱い |
| 分類器の panic | 判定不能 → master 専用扱い |
| gate 本体の panic | `run_pretooluse_guarded` が exit 2（block） |
| SendMessage の宛先が確かめられない（repo の外では `main` と自セッションの subagent 以外） | Deny |
| launcher が binary を見つけられない | `gate` は deny JSON、`hook *` は stderr + exit 1 |

master 専用でない Bash は、heartbeat に失敗しても allow のまま（判定がそこに依存しないため。
失敗は stderr に出す）。SessionStart / UserPromptSubmit で役割を判定できないときは、
additionalContext に「役割を判定できない（判定不能）。master 専用操作は Deny される」と出す
（沈黙にしない）。

## hook 配線（`hooks/hooks.json`）

| event | command | 動作 |
|---|---|---|
| SessionStart | `session-master hook session-start` | register。役割・master・（master なら）queue 件数を additionalContext に出す |
| UserPromptSubmit | `session-master hook prompt` | heartbeat。昇格/降格の明示、member には未配達 results（配達済みにする）、master には件数と先頭 item |
| PreToolUse (`Bash\|SendMessage`) | `session-master gate` | §設計の判定。呼ばれるたびに heartbeat |
| PostToolUse (`Bash`) | `session-master hook drain` | master なら pending の push/rollout を drain（後述）。member は何もしない |
| Stop | `session-master hook drain` | 同上（Stop 時にも取りこぼしを drain） |
| Stop | `session-master hook stop` | heartbeat。block しない。master で queue が残れば systemMessage |
| SessionEnd | `session-master hook session-end` | leave（master なら最古 live member に即交代） |

panic barrier: PreToolUse は `harness_core::hook::run_pretooluse_guarded`、Stop は
`harness_core::gate::run::run_guarded`（stdin 読み取り失敗は `read_stop_payload_guarded`）。
session-start / prompt / session-end は `catch_unwind` で包み、panic は stderr + exit 1。
`run_hook` はどこにも使わない。

## drain（master の自動処理・coalescing）

member の push / rollout 依頼は queue に積まれるだけでは誰も処理しないため、master が
`session-master drain`（CLI）または `hook drain`（PostToolUse(Bash) / Stop）で処理する。

- **push は coalesce**: pending の `push` が N 件あっても、main tree（repo root の checkout、
  main 系 branch）が clean（tracked の変更なし、MERGE_HEAD / CHERRY_PICK_HEAD / REVERT_HEAD /
  rebase 途中なし）なら `git push origin <main>` を**1 回**だけ実行し、N 件すべてを done にする。
  `main == origin/main` なら push せず「nothing to push」で done。dirty / MERGE_HEAD なら
  push せず pending のまま（exit 0、deferred）。判定不能（git 失敗・state が読めない）は
  push しない（exit 2）。push の失敗・timeout は `failed` として結果に残る。
- **rollout も coalesce**: pending の `rollout` N 件に対し `SESSION_MASTER_ROLLOUT_CMD`
  （未設定なら main tree の `scripts/rollout-plugins.sh`、cwd は main tree）を**1 回**実行。
  各 request の引数は allowlist（`--plugin <name>`（複数可）/ `--canary` / `--dry-run`）だけ渡す。
  引数なしなら `--canary` を付ける。未知フラグ・rollout 以外のコマンドは item を理由付きで failed にし、
  script は実行しない（既定へのフォールバックなし）。coalesce 時は plugin を和集合（`--plugin` 無しの
  request があれば全 plugin）、`--canary` は 1 件でも要求があれば付与、`--dry-run` は全件が要求したときだけ。
  push と同じ clean 条件を要求し、`rollout.lock`（flock）で複数 drain の同時 rollout を防ぐ。
- **hook は待たない**: push も rollout も切り離した background プロセス（`drain --push-only` /
  `drain --rollout-only`。別 process group・stdio なし、hook 終了後も生き残る）で実行し、hook は
  予算 `SESSION_MASTER_PUSH_BUDGET_MS`（既定 25 秒、上限 50 秒に clamp。hook timeout 60 秒未満）以内に必ず返る（本 repo の pre-push は約 225 秒かかるため同期 push は不可）。push の上限は 30 分
  （超えた時だけ process group を kill）。push が**実際に landed してから**依頼を `done` にし、
  失敗時は依頼を `pending` のまま `result` に失敗内容を記録し、group dir の `push-backoff.json`
  （失敗時の HEAD と `failed_at`。時刻は `SESSION_MASTER_NOW` 準拠）を書く。**hook drain は、main の HEAD が
  失敗時と同じで、かつ `SESSION_MASTER_PUSH_RETRY_SECS`（既定 1800、[60, 86400] に clamp、不正値は既定）
  未満の間は push を起動せず**、reply の `push.backoff` に理由を返す。HEAD が変わるか窓が過ぎれば再試行する。
  record が読めない・壊れている・HEAD を取れない場合は判定不能として push しない（`push.backoff` にそう書く。
  record が無ければ backoff なし）。CLI の `drain` は backoff の対象外で常に試行する。push 成功（および
  main == origin/main）で record を消す。push 前の `git rev-parse` 失敗も依頼の `result` に記録し、失敗として
  backoff に数える。
  CLI の `drain` は両方を同期実行する（push 上限 300 秒、失敗は `failed`）。
  `drain.lock` は background push が保持し、二重 push を防ぐ（取れなければ skip、次回に回る）。
- **member の drain は拒否**（exit 1。ただし選出（elect）・touch で state を更新することはある）。
  master が落ちても、選出で昇格した member が
  次の drain で旧 master の pending を処理する（failover）。
- **lock の下で master を再確認する**（2026-12-22）: drain は `drain.lock` / `rollout.lock` を取った直後に state を読み直し、
  もう master でなければ（冒頭の確認と lock の間に takeover された）何も実行せず `not_master` を返す。item は pending のまま残る。
  state を読めなければ error（何も実行しない）。
- 各依頼の結果は item の `outcome` / `result` に記録され、依頼元は `results` / 次の prompt で受け取る。

## CLI

`register [--name N]` / `heartbeat` / `leave` / `name <NAME>` / `role` / `status` /
`request --kind push|rollout|merge|relay|other --command C [--note T]` / `next` /
`complete <ID> --outcome ok|failed [--result T]` / `results [--ack]` / `drain [--rollout-only]` / `gate` /
`git-hook pre-commit|pre-push` / `hook session-start|prompt|stop|drain|session-end` / `--version`。
`--session` 省略時は `CLAUDE_CODE_SESSION_ID`、`--cwd` 省略時はカレント。
exit: 0 = ok（role は master）、1 = 拒否（member / in_progress でない。role は member）、
2 = 判定不能（stderr に理由）または usage error。

### takeover（届かない master からの引き継ぎ、2026-12-22）

`session-master takeover --reason T`: 呼び出したセッションが master になる（仕様:
`docs/specs/session-master-takeover.md`）。選出はプロセスの生死を優先するので、idle なバックグラウンド
セッションのように**生きているが誰も開けない master** は降格せず、以前は kill するしかなかった。
ユーザーが引き継ぎを指示したときだけ使う（reason は self-declared で、指示の有無は CLI から観測できない）。

- 成功: `{"master": <me>, "previous": <旧 master|null>, "taken_over": true}`。state の `takeovers`
  （直近 20 件、`status` にも出る）に `{from, to, at, reason}` を記録し、旧 master の次の prompt に
  降格と「takeover by <me>: <reason>」を通知する。旧 master のプロセスは止めない。
- 既に master: 何も変えず `taken_over: false`。
- 拒否（exit 1・master と takeovers は変えない。呼び出し元の heartbeat だけは保存される）: `--reason` が空、queue に `in_progress` の item がある
  （旧 master が実行中かもしれず二重実行を防げない）、`drain.lock` が保持されている（background push 実行中）。
- state / lock を判定できない: exit 2。
- gate: member が自分の session で呼ぶのは Allow、他セッションの `--session` 付きは Control として Deny。

### git hook による join（2026-12-13）

session-master の有効化前に起動した Claude session は plugin hook を読み込まず、register されないまま
push できてしまう。Bash の呼び出しは必ず環境変数 `CLAUDE_CODE_SESSION_ID` を持ち、git hook はそれを継承する。
そこで repo の `.githooks/pre-commit` / `.githooks/pre-push` から `session-master git-hook <hook>` を呼び、
plugin の hook 経由でなくても確実に group へ join させる。

- session id 無し（人間の端末の git）: 何もせず exit 0（push は従来どおり push grant が統べる）。
- session id あり: git common dir の group へ冪等に register + heartbeat（live master が無ければ master、あれば member）。
- `pre-commit`: commit を止めない。join に失敗したら stderr に警告するだけ。
- `pre-push`: master は exit 0。member は exit 1 で、master の session を名指しし、`push` 依頼を master の queue に
  積む（同一 session の pending 重複は積まない）。状態を読めない・lock 失敗・git common dir を決められない等の
  判定不能は exit 2（push を止める。CLAUDE.md §3）。
- `.githooks` 側の配線: バイナリは `~/.claude/plugins/installed_plugins.json` の `session-master@yukineko` の
  `installPath` + `/bin/session-master`（テスト用に環境変数 `SESSION_MASTER_BIN` で上書き可）。pre-push は
  session id があるのにバイナリを解決できない／非 0 で終了したら push を止め、push grant の確認より前に走る。
  pre-commit は missing でも黙ってスキップする。
- master 自身の背景 push（`drain --push-only`）は master の env を継承するので pre-push を通る。

環境変数: `SESSION_MASTER_HOME` / `SESSION_MASTER_NOW`（テスト用の時刻注入）/
`SESSION_MASTER_TTL_SECS` / `SESSION_MASTER_MAIN_BRANCHES`。

## 有効化手順

この版では rollout も enabledPlugins の変更もしていない。有効化するときは:

1. `scripts/build-plugin-bin.sh session-master` で `bin/session-master-<os>-<arch>` を作る。
2. `scripts/rollout-plugins.sh` で稼働ハーネスへ反映する（手動 `cp` はしない）。
3. `~/.claude/settings.json` の `enabledPlugins` に session-master を加える。
4. 各セッションで `session-master name <NAME>` を実行し、SendMessage の宛先名を登録する。

## 暫定の扱い（coordinator 裁定 2026-11-22）

次の各点は **暫定** であり、運用を見て見直す:

1. PreToolUse gate は `harness_core::hook::run_pretooluse_guarded`、Stop は
   `harness_core::gate::run::run_guarded` で panic barrier を張る。`run_hook` は使わない。
2. askrelay（セッション内 subagent の Ask relay）は変更しない。この gate の対象は
   **セッションを越える** SendMessage。
3. SendMessage の宛先名は `session-master name` で登録する。宛先が master または
   自セッションの subagent と確かめられないときは Deny。
4. master の queue が残っていても Stop は block せず、systemMessage で知らせるだけ。
5. GATE_CRATES には登録しない。
6. **限界**: この gate は Claude Code の PreToolUse を通る呼び出しに掛かる**協調的な制御**であり、
   認証ではない。`session-master` CLI は `--session` / `CLAUDE_CODE_SESSION_ID` の値をそのまま
   自分の id として信じるので、gate を通らない経路（人間の端末、hook を無効にした session、
   gate が読めない形で実行されたプログラムの中など）から CLI を直接呼べば、他セッション
   （master を含む）の id を詐称して `next` / `complete` / `leave` 等を実行できる。
   gate 側は member の Bash で、master 専用 subcommand（`next` / `complete` / `gate` / `hook`）、
   自分以外の `--session`、`CLAUDE_CODE_SESSION_ID` の代入を含む `session-master` 呼び出し
   （絶対パス・wrapper・`bash -c` 経由を含む）を Deny する（queue には積まない）が、
   CLI 単体での id 詐称そのものは防げない。
7. **Bash 検出の残る限界（0.1.4）**:
   - script ファイルの**中身は読まない**。`bash x.sh` / `source x` / `python3 x.py` /
     `make` / `npm test` / cargo alias・build.rs などが内部で push しても検出しない
     （名前が `rollout-plugins.sh` の script だけは rollout 扱い）。
   - 未知のプログラムは、引数に git 等の名前が**現れない**限り allow する（全面 Deny にすると
     通常の member 作業が止まるため）。引数に名前を出さずにコマンドを実行するプログラム
     （設定ファイルから読むもの等）は検出しない。`sed` の `e` コマンドも読まない。
   - 既知の安全リスト（echo/cat/ls/grep/rg/sed/jq/cargo/rustc/rustfmt 等）は引数を見ない。
     `tdd --cmd`・`trap`・`alias`・`rustup run`・`tar`・`zip`・`fd`・`rg --pre` は安全リストから外し、
     未知プログラムとして引数を見る。
   - **過剰検出（0.1.7 で絞った）**: 非 literal 引数の `rg`、`bash "$f"` のように最後の path
     要素が展開される script 指定は Deny になる（`. "$HOME/.cargo/env"` のように最後の要素が
     literal なら名前で判定して allow）。
     - 非 literal の command 名（`$EDITOR a.rs`）は、引数が 1 つ以上あり全部 literal で、
       次のどれにも当たらないときだけ allow（0.1.9 で語彙リスト依存をやめ fail-closed に）:
       master 専用になりうる git subcommand 語（push/merge/pull/rebase/reset/branch/fetch/
       update-ref/symbolic-ref/checkout/switch…）・`next`/`complete`/`gate`/`hook`・`--session`・
       git 等の sensitive program 名・git `-c key=value`・subcommand 位置の裸の語（`$G sy origin main` の
       `sy`: alias の可能性。`README` のような拡張子なしの語もここで Deny になる）。`-c CODE`
       （key に `.` がない）は literal の `bash -c` と同様に CODE を program として解析する。
       引数なしの `$X`・非 literal 引数は判定不能のまま。
     - 引数を実行しないと分かっているプログラム（`info`、`brew install` 等、`fd`（`-x`/`-X` なし）、
       `docker|podman logs|ps…`、`npm|pnpm|yarn|bun test|run|install…`）は、引数が git/ssh 等の
       名前でも data とみなして allow。subcommand は global option とその値（`--config X`、
       `--prefix X`）を読み飛ばしてから取る。`docker exec` は container 内のコマンドを program として
       判定する（`docker exec c git status` は allow、`… git push` は Deny）。`man` は
       `-P/--pager/-H/-B` の値を program として判定する。`MANPAGER`/`PAGER`/`EDITOR`/`GIT_SSH_COMMAND`
       等の env（前置代入・`export`/`env`）の値も program として判定する。それ以外の未知プログラムは
       従来どおり wrapper 扱い。
     - `cd /絶対パス && …`（`&&` だけで到達し、`&&` で後続に繋がる 1 stage）は、その後ろの
       HEAD を動かす git をその directory で判定する（feature worktree への `cd && git merge main` は allow）。
       相対・`-`・引数なし・`;`/`||`/パイプ経由・chain 後続の statement は従来どおり判定不能。
     上記はコードからの予測で、通常作業コマンド群に対する gate の観測による測定は未実施
     （計測用 script の実行が blastguard に止められたため）。
   - **GitHub API 経由の merge/push（0.1.7）**: `gh api` と `curl`/`wget`/`http`/`xh` が write
     （`-X PUT/POST/PATCH/DELETE`、`-f/-F`/`-d` 等のフィールド・データ。明示 GET/HEAD は read）で
     `repos/…/merge`・`merges`・`merge-upstream`・`git/*`・`contents/*` を叩くと master 専用。
     write なのに endpoint/URL が静的に読めない場合は判定不能（Deny）。0.1.9: endpoint/URL は
     生テキストでなく解決後の literal 値で判定する。`gh api graphql` の query が `@file`/`@-`/`--input`
     由来なら中身が不明なので Deny、`curl -K/--config` は Deny、`.../git-receive-pack` への write は
     push、`gh repo sync` は master 専用、`gh` の最初の語が既知 command でない（alias/extension）なら
     Deny。httpie の値を取る option（`-a` 等）と取らない option（`-b`）を区別する。
   - **書いたファイルの実行（0.1.7）**: 同じ program 内で `cp`/`mv`/`ln`/`install`/`rsync`/`tee`/`dd of=`/
     リダイレクト/`curl -o` で書いた path（0.1.9: `//`・`/./`・`..` を正規化し、相対 path は追跡中の
     literal `cd` から解決。ディレクトリへのコピーは `dir/basename(src)` にだけ着地し、再帰コピー・
     読めない source のときだけ配下全体）を、command 名・shell/インタプリタの
     script 操作数・`source` として実行すると、中身が読めないので判定不能（Deny）。
     `cp scripts/rollout-plugins.sh /tmp/r.sh && bash /tmp/r.sh`・`cp /usr/bin/git /tmp/g && /tmp/g push` が該当。
     正当な「書いて実行」（heredoc で script を作って走らせる等）も止まる。
   - **`git commit` on main は allow のまま**: verifier の P7 は main 上の `git commit -m m` の
     Deny を求めるが、SPEC §5.1 と既存テスト（`gate_bash::member_non_push_commands_allowed`・
     `gate_bypass::control_member_benign_allowed`）は同じ cwd（main 上の repo）での
     `git commit -m ...` の allow を求めており、両立しない。裁定待ち。
