# fde

Forward Deployed Engineer 用の harness。外部の target リポジトリに対して、推定した仕様を人間に批准させ、
批准前の変更を拒否し、要件ごとの RED / GREEN 証跡を target の外に記録する。Rust 製の決定論バイナリと
`/fde` skill から成る。

## 状態(導入状況)

**rollout・enable 済み。** 2026-11-03 に一度 parked(rollout と enable の保留)とされたが、同日のユーザー裁定で
解除され、`scripts/rollout-plugins.sh` で配布・有効化された(`scripts/parked-plugins.json` の経緯メモを参照)。
稼働ハーネスに反映されるのは `scripts/rollout-plugins.sh` を実行した版だけである。

## 対象プラットフォーム

**Unix 系(WSL を含む)が対象。Windows は対象外。**(2026-11-03 のユーザー裁定。制限ではなく対象範囲の定義)
`src/target.rs` は `std::os::unix` を使う。evidence の CMD は、macOS では
`sandbox-exec -p <生成 profile> /bin/sh -c CMD`、**Linux(WSL)では bubblewrap(`bwrap`)** で書き込みを閉じ込めて実行する
(spec `fde-evidence-confine`。Linux は 2026-12-07 のユーザー裁定 ab3d047d)。
書き込みを許すのは target root・fde が CMD ごとに作る私有 TMPDIR(CMD の `$TMPDIR`。実行後に削除し、削除失敗は
stderr の警告だけで判定と記録は変えない)・`/dev/null`・`/dev/tty`・`$CARGO_TARGET_DIR`(設定時)・
`$CARGO_HOME/{registry,git}`(未設定なら `$HOME/.cargo/{registry,git}`)・`$RUSTUP_HOME`(未設定なら
`$HOME/.rustup`)だけで、それ以外(親の `$TMPDIR`・`/private/tmp`・`/private/var/folders`・`$HOME` など)への
書き込みは拒否される。CMD 内の一時ファイルは `mktemp -p "$TMPDIR"` で作る(素の `mktemp` は macOS では
`/var/folders/<user>/T` に書くため拒否される)。読み取りとネットワークは制限しない。拒否された書き込みは CMD の環境の一部として扱い、
CMD の終了ステータスを通常どおり判定する。CMD の前に毎回 `sandbox-exec -p <profile> /usr/bin/true`(Linux は
下記 bwrap の preflight)で preflight を行い、launcher が無い・起動できない・probe が非 0・macOS でも Linux でも
ないときは CMD を実行せず、何も記録せずに exit 2(判定不能、理由は stderr)とする。したがって **evidence
red/green/pass は macOS と Linux(bwrap あり)で記録できる**。
閉じ込めを変更・無効化する env var や flag は無い(差し替えは `#[cfg(test)]` のテスト専用)。macOS でも Linux
でもないホストでの拒否経路はコンパイル確認のみで、実行を観測していない。

**Linux は bwrap で閉じ込め**: `bwrap --die-with-parent --ro-bind / / --dev /dev --remount-ro /dev --proc /proc <許可リストの --bind> /bin/sh -c CMD`
(`--ro-bind` だけだと /dev が nodev になり git が `/dev/urandom` を開けず commit できないため、最小の /dev を読み取り専用で載せ直す)。
許可リストは上と同じ(`/dev/null` と `/dev/tty` は `--dev-bind`、他は `--bind`)で、それ以外は読み取り専用。
bwrap は固定の絶対パス `/usr/bin/bwrap` → `/bin/bwrap` だけを探す(**`PATH` は探索しない**。偽物の bwrap で閉じ込めを
無効化されるのを防ぐため)。存在しない許可リストの項目は bind できないので除外する(書き込み権限が減るだけで増えない)。
たとえば未作成の `$CARGO_TARGET_DIR` は CMD から作れない。CMD の前に毎回 2 つの preflight を行う:
(a) bwrap で `/usr/bin/true` を起動して成功すること、(b) bwrap の中で許可リスト外の既存ディレクトリ(私有 TMPDIR の
親、無ければ `$HOME`。bwrap の外で同じ書き込みが成功することを確認した場所だけを使う)への書き込みが失敗し、私有
TMPDIR への書き込みが成功すること。許可外に書き込めてしまったら閉じ込めが効いていないとみなし exit 2 とする。
bwrap・probe の失敗も CMD を実行せず何も記録せず exit 2。**bwrap が存在しない場合の経路は未観測(テストしていない)**。
このホストには bwrap があり、PATH を空にする等のテストは書いていない。

## 役割分担

- **LLM(`/fde` skill と委譲先 agent)**: target の読解、要件素材と逐語引用の作成、テスト記述、実装。
- **`fde` バイナリ**: target の解決、spec の登録と批准の記録、批准前変更の拒否(PreToolUse gate)、
  証跡の記録と完全性の判定。
- **specforge**: `specforge draft` だけを再利用して下書き spec(Spec IR TOML)を作る。config と出力は
  fde の state dir 側に置き、target には置かない。`specforge ratify` / `specforge queue` は使わない。
- **tdd / condukt**: RED / F→P オラクルの証跡(`tdd red` / `tdd green` / `tdd oracle`)と、実装の委譲
  (`condukt` / `condukt-loop`)。テスト agent と実装 agent は分ける。

## target の解決

`TARGET` はどのサブコマンドでも省略可能な位置引数。

- 省略時は、呼び出し cwd を含む git top-level(`git rev-parse --show-toplevel` を cwd で実行)。
  cwd が git work tree の外なら判定不能(exit 2)。素の cwd へのフォールバックは無い。
- 相対パスは呼び出し cwd 基準。パスは実在し、symlink 解決後の正規パスにし、それを含む git top-level 全体が target。
- 継承された `GIT_DIR` / `GIT_WORK_TREE` / `GIT_INDEX_FILE` などは probe から除かれる。
- state key は正規化した top-level パスの SHA-256(16 進)。同じ repo を別の書き方・別の下位ディレクトリから
  指しても同じ state を共有する。

## コマンドと終了コード

| コマンド | 内容 | 終了コード |
|---|---|---|
| `fde resolve [TARGET]` | `{"root", "state_key"}` を JSON で出力 | 0 解決 / 2 判定不能 |
| `fde begin [TARGET] --spec FILE` | 下書き spec を登録。target は未批准になる | 0 登録 / 1 拒否(spec が無い・ファイルでない・target の中にある)/ 2 判定不能 |
| `fde ingest check --source FILE... --req REQ.md --questions QUESTIONS.md` | 顧客文書(`--source`、1 個以上)から起こした req.md(`## ` 候補ごとに `> [src: FILE:N]` / `FILE:N-M` の逐語引用が 1 つ以上)と questions.md(`- ` 質問ごとに引用、または `質問なし` のみ)の引用が、引用元の指定行(1 始まり、`\r` を除き `\n` で連結)の部分文字列として逐語で一致するかを検査する(空白正規化・大文字小文字の無視はしない)。target・state は読み書きしない | 0 全整合(stdout に `ok`)/ 1 不整合(引用の不一致・行番号 0・範囲外・TEXT が空、引用の無い候補・質問、`質問なし` と質問の併存、質問が無く `質問なし` も無い、`--questions` の不在。stderr に 1 件 1 行、stdout は空)/ 2 判定不能(`--source`・`--req` や `--questions`〈不在以外〉が読めない・非 UTF-8、`## ` 候補が 0 個・req が空、番号が数でない・`]` が無い・オーバーフロー、最初の `## ` 見出し前の引用、引用元がどの `--source` にも一致しない・basename 重複、`--source` が `--req`/`--questions` と同一) |
| `fde intake --task ID --spec FILE [TARGET]` | backlog タスク ID を `backlog next --claim --id ID` で確保し(指定 ID だけを claim。claim できなければ backlog が exit 1 で何も確保しない)、`fde begin --spec` と同じ登録をし、リンク(task id・hashkey・session id)を state dir の `intake.json` に記録する。登録済み target への `fde intake` は拒否。リンク済み target への `fde begin` は拒否(`fde forget` が先)だが、intake した本人のセッションが未批准かつ evidence の records 0 件の間だけ spec を差し替えられる(intake.json・owner は不変)。linked worktree を持つ repo の primary 作業ツリーは `fde begin` / `fde intake` とも exit 1 で拒否(判定不能は exit 2) | 0 確保・登録 / 1 拒否(pending でない・他者が確保・登録済み・begin 拒否。claim は解放される)/ 2 判定不能(backlog が無い・異常終了・出力が読めない) |
| `fde intake done [TARGET]` | `fde report` が 0 のときだけ、現 epoch の RED 記録の cmd と HEAD で `backlog done ID --test CMD --red-rev REV` を実行する。**その後**、claim した課題の tags に応じて書き戻す: `hyp:<ID>` ごとに `hypothesis await-measurement <ID> --run <spec id>`、`compass` なら `compass suggest-verdict` の `suggested` で `compass outcome`（fde-t9）。書き込み先が判定できない（tags 不明・`hyp:` の ID が空・実行ファイルや charter が無い）ときは `backlog done` を呼ばず exit 2 | 0 完了 / 1 拒否(リンク無し・report が 0 でない。backlog は触らない)/ 2 判定不能(書き戻しの失敗〈`backlog done` は済み。手で実行するコマンドを stderr に出す〉・`backlog done` 失敗・backlog が無い・RED 記録が読めない) |
| `fde ratify [TARGET] [--spec FILE]` | 登録 spec の批准を記録(内容の SHA-256 を fingerprint とし、target の HEAD コミットと dirty かどうかも記録する) | 0 記録 / 1 拒否(未登録、または FILE が登録 spec でない)/ 2 判定不能(HEAD・dirty が判定できない場合を含む。例: コミットが 1 つも無い repo。このとき何も記録しない) |
| `fde ratify --delegated --verdict FILE [TARGET]` | **委任批准**(下の「委任批准」)。verifier の verdict を根拠に登録 spec の批准を記録し、委任の記録を `ratification.json` に、verdict の複製を `ratify-verdict.json` に残す。`--spec` とは併用できない。`--delegated` の無い `fde ratify` は従来どおり人間専用 | 0 記録 / 1 拒否(設定が delegated-reversible でない・linked worktree でない・blocking な仮定が残る・verdict が不正または未解決・verdict が target の中にある・未登録。**何も書かない**)/ 2 判定不能(`.git` が判定できない等) |
| `fde status [TARGET]` | 批准状態の照会 | 0 批准済み / 1 未批准(未登録・批准後の spec 変更を含む。TARGET が存在せず、登録済み target の root〈最も近い既存の祖先を正規化して比較するので symlink 経由の綴りも一致。記録された root そのままの綴りも可〉だった場合も 1 で、stderr に `gone` と `fde forget` を出す)/ 2 判定不能(state が読めない・壊れている、存在しない TARGET が登録済み root でもない、批准記録後に spec が読めない・無い) |
| `fde wait [TARGET] [--timeout SECS]`(fde-t14 R3) | 批准されるまで 2 秒間隔で状態を読むだけでポーリングする(何も書かない。既定 timeout 600 秒)。0 批准済み / 1 timeout で未批准 / 2 判定不能(未登録・state が読めない・不正な `--timeout`)。gate は、コマンド語が PATH 解決の `fde` そのもの、またはインストール済み plugin の bin の絶対パスで、引数が [TARGET] と [--timeout SECS] だけの単独呼び出しを未批准でも allow する(`./fde`・他の絶対パス・環境変数前置・展開・連結・リダイレクトは従来判定) | exit code |
| `fde forget [TARGET]` | 証跡ゼロ・同一プロジェクト(同じ git repo の worktree。common dir 一致)が確定したときだけ、批准済みでもモデルが `fde forget` / `fde forget <安全な1語>` で自分の登録を消せる(N12 を 2026-12-11 に緩和)。それ以外は人間に Ask(質問文に `[fde-forget <state_key>]`、回答 `削除する`)し、`fde forget --by-ask [TARGET]`(承認が現登録に有効なときだけ消す。無い・無効は exit 1 で何も消さない)で消す。target の state dir `<state_dir>/targets/<state_key>/` を丸ごと消す(登録・批准・証跡)。中身はパースしないので壊れた登録も消せる。target 自体には一切触れない。key は、存在する TARGET(省略時は cwd)なら git top-level。存在する TARGET を git が解決できない(例: `.git` を消して repo でなくなった登録 root)ときは TARGET の正規化パスで引くので、そうなった登録 root も消せ(0)、未登録の非 git ディレクトリは拒否(1、理由に git の失敗を含む)。TARGET 自体を正規化できなければ 2。TARGET 省略(cwd)にはこの代替は無い(2)。存在しない TARGET は最も近い既存の祖先を正規化したパス、次に字句的な絶対パスで引く | 0 削除 / 1 拒否(その key の state dir が無い = 未登録)/ 2 判定不能(解決できない・消せない。消せないときは何も消していない。`targets/` の外へ移した後に削除だけ失敗した場合は、未登録になったが残骸が残っている旨を理由に出す) |
| `fde gate` | PreToolUse hook の入口(stdin で payload を読む) | 0 allow / 2 deny |
| `fde stop-gate` | Stop hook の入口(stdin で payload を読む)。この session が owner の登録済み target を `fde report` と同じ関数で判定し、未完了なら `{"decision":"block","reason":...}`(target root・未完了の要件 id・`fde report` を名指し)を stdout に出す。owner の target が無い／全て完了なら stdout は空。判定不能(state・登録・証跡・owner.json が読めない、session_id 欠落、stdin が JSON でない)は `stop_hook_active` が false なら block、true なら `{"systemMessage":理由}` 付きの allow(沈黙しない)。panic は `run_guarded` で fail-closed。未批准で人間のみ批准の target(`ratify = "human"`、または target.toml が読めず human-only 扱い)と、批准済みだが target.toml が読めない target は block せず systemMessage 付き allow(Stage 3 piece 2。委任批准の未批准は従来どおり block)。transcript の最後の user 発話が明示的な停止指示(`stop_intent`)なら block せず systemMessage 付き allow(piece 3。transcript が無い/読めないときは停止意図なし)。**P-driver(Stage 3 piece 4、flow の Stop gate を `src/p_driver/` へ移植。意味は不変)**: 毎回の stop で P-report と並べて評価し、どれかが block なら block(D-1)。この session の driver 登録(backlog driver registry の project バケットのみ。`session-worktrees` バケットは対象外)が生きていて、`backlog next` の pending task か自 run `flow-<SESSION>`(D-5)の claim が残っていれば block(`stop_hook_active` でも block)。`condukt state is-claimed` が他 run の保持と肯定した task は数えない。`condukt circuit check`(compaction 軸なし)が trip なら systemMessage 付き allow。判定不能(backlog/condukt が見つからない・異常終了・出力が解釈不能など)は毎回 `could not determine ... UNCHECKED` の systemMessage 付き allow で、P-report の block を隠さない。`backlog`/`condukt` は `harness_core::plugin_bin::resolve`(plugin cache → PATH)で解決する。P-driver は明示的なユーザー停止でも block する(flow に免除がなかったため)。**P-condukt(Stage 3 piece 5a/5b、autoflow の Stop gate を `src/p_condukt/` へ移植。パス・環境変数名は autoflow のまま: `~/.autoflow/state/<session>.json`・`~/.autoflow/config.toml`・`~/.autoflow/state/log.jsonl`・`AUTOFLOW_DISABLE`・`~/.condukt/state/<project_key>/run-*.json`)**: A1 = project の condukt run に pending(pending/failed/古い running)が残っていれば進捗ベースで block(pending 数が減る限り継続、`stuck_threshold` 回連続で減らなければ可視の escalation。再入でも block)。A2 = `backlog lock status` が他セッションの live driver を肯定したら黙って allow。A4 = driver 稼働状況・condukt run-state・session_id が判定不能なら初回は block(「判定不能」)、連続再入は `systemMessage` 付き allow で `log.jsonl` に `bounded_allow` を記録。A3 = 明示停止なら allow。A8 = config の `enabled=false`/`AUTOFLOW_DISABLE=1` で allow。どれかが block なら block(D-1)で、P-condukt の判定不能・stand-down・無効化は P-report/P-driver の block を隠さない。`backlog` へ問い合わせるのは継続フェーズ(エンゲージ済みで condukt run を判定する局面)のときだけ。**A5 delegation audit(Stage 3 piece 6、`src/p_condukt/delegation_audit.rs`)**: 継続フェーズで live driver の stand-down の後・pending 判定の前に、transcript の実行済み Bash `tool_use` だけを証拠に「`backlog lock acquire` を実行した /flow 駆動 session で、transcript が挙げた run id に terminal な task があるのに `fugu-router record`(`flow-delegation` / `--delegation`)が無い」場合に session 1 回だけ block する(`delegation_audit_warned` を `~/.autoflow/state/<session>.json` に永続化、`stop_hook_active` は見ない)。判定不能(transcript・run-state が読めない等)は autoflow 同様 fail-soft で非発火。P-report/P-driver の block と互いに隠さない。repeat ledger による waiver は移植していない | 常に 0(判定は stdout の JSON。stdout 書き込み失敗のみ 2) |
| `fde stop-gate`(background_tasks advisory, fde-t14 R1) | Stop payload の `background_tasks` が 1 件以上の配列のとき、この session の既知の未完了 target による block を `{"systemMessage":...}` の advisory に落とす(`decision` なし。target root・「未完了」・件数を含む)。落とすたびに `<state dir>/stop-advisory.jsonl` へ 1 行(session・root・件数・unix 時刻)追記し、追記に失敗したら block のまま。`fde report` が advisory の件数と最終時刻を出す。`background_tasks` が空配列・キー無し・配列でない・壊れている、および判定不能(列挙失敗・session_id 欠落・evidence 判定不能・owner.json 不良)は従来どおり block。P-driver の block は advisory でも優先。所有ブランチ(P-branch, 2026-12-22 改訂 fde-stopgate-bg)も同様で、session が所有する branch に main へ未 merge の commit があっても background_tasks が 1 件以上の間は block せず systemMessage の通知にし(branch 名と merge が要る旨を含む)、root の和集合(未完了 target と所有 worktree、同一パスは 1 行)を同じ ledger へ最終出力が通知のときだけ追記する。所有関係が判定不能なら初回 block(再入は有界 allow)、P-driver・P-condukt は background 中も block | stdout の JSON のみ |
| `fde prompt-submit` | UserPromptSubmit hook の入口(Stage 3 piece 7、autoflow A6 の移植)。最初の空白区切りトークンが `/flow`・`/flow:<skill>`・`/fde:loop` のプロンプトを、payload の `permission_mode` が厳密に `bypassPermissions` でない限り `{"decision":"block","reason":...}` で止める。payload が JSON オブジェクトでない・`prompt` が文字列でない・上記プロンプトで `permission_mode` が無い／文字列でない、は判定不能(reason に「判定不能」)で block。それ以外のプロンプトは stdout 空で通す。accept した prompt では、直前の `fde pre-compact` が書いたこの session の再開マーカーを一度だけ `hookSpecificOutput.additionalContext` として注入して削除する(block したプロンプトはマーカーを消費しない)。panic は `run_guarded` で fail-closed | 常に 0(stdout 書き込み失敗のみ 2) |
| `fde pre-compact` | PreCompact hook の入口(Stage 3 piece 7、autoflow A7 の移植)。この session が owner の登録済み target(`owner.json` が session を指す。`fde stop-gate` と同じ事実)がある場合だけ、再開マーカーを fde の state dir 配下の `compact-resume/` に session 単位で書く。owner target が無ければ何も書かない。session_id が無い・state が読めない等の判定不能は `{"systemMessage":...}`(「判定不能」を含む)を出してマーカーを書かない。compact は決してブロックしない。判定を持つ hook ではなく `run_hook` 配下で動くため、内部で panic した場合は握り潰されて exit 0・マーカーもメッセージも残らない(結果は「compact 後に再開メモが注入されない」だけ) | 常に 0 |
| `fde stop-gate`(所有ブランチ, 2026-12-15 D2/D3) | この session が所有する(`<HOME>/.backlog/drivers/session-worktrees/<fnv1a64(session_id)>.driver` の `project` の worktree で checkout 中の)ブランチが、main の祖先でない commit を持つ間の stop を block する(理由にブランチ名と worktree を出す。ユーザーの明示的な停止指示は除く)。所有関係が読めない・main を解決できないときはこの軸では block せず、`session-<id8>` か worktree パスを名指しした `systemMessage` を出す(沈黙しない)。session-master の queue に pending があっても、block の理由にも解除の理由にもならない(D3)。 |
| `fde evidence red\|green\|pass --req ID --cmd CMD [TARGET]` | target root で CMD を書き込み閉じ込め(macOS は `sandbox-exec`、Linux は `bwrap`)下で実行し、終了ステータスで記録可否を決める(閉じ込めの拒否は 2) | 0 記録 / 1 拒否 / 2 判定不能 |
| `fde evidence green ... --tdd-task TASK` | 任意(red/pass でも受理するが green だけが見る)。CMD が通った後・記録前に target root で `tdd oracle --task TASK` を実行する(tdd は plugin cache→PATH で解決)。exit 0 なら GREEN を `tdd_task` 付きで記録、exit 1 なら exit 1(記録なし)、exit 2・その他非0・signal・tdd 不在は exit 2(記録なし)。CMD 失敗時は tdd を呼ばない。`fde report` は該当行に `tdd: TASK` を出す | 0 / 1 / 2 |
| `fde evidence red\|green\|pass ... --author ID` | 任意。記録者を行に保存する。GREEN の author が現エポックの同 req・同 CMD の RED の author と同じなら exit 1(記録なし)、空 author は exit 2。author 無しの記録は `fde report` に `author: unknown` と出る | 0 / 1 / 2 |
| `fde evidence verify [TARGET]` | 全要件が RED→GREEN で検証済みか(PASS のみの要件は完了に数えない) | 0 完了(全要件が RED の後に GREEN)/ 1 欠け(unresolved・unmeasured・PASS のみの要件を stderr に列挙)/ 2 判定不能(未批准・要件ゼロ・ledger 不整合、および下の「HEAD の来歴」規則を満たさない・判定できない場合を含む) |
| `fde baseline --cmd CMD [TARGET]` | 回帰ベースライン(fde-a3)。批准済み target で、HEAD が ratified HEAD と一致し作業ツリーが clean のときだけ、evidence と同じ実行器(閉じ込め・タイムアウト)で CMD を実行し、出力(stdout と stderr)の libtest 行 `test <name> ... ok` / `... FAILED` を解析して、合格名集合・FAILED 名集合・CMD 終了ステータス・ratified HEAD・spec fingerprint・CMD を state dir の target 配下 `baseline.json` に原子的に保存する。`fde report` はこの記録があると CMD を再実行し(他の evidence 判定が Clean のときだけ。結果は (baseline.json の sha256, HEAD) キーで clean なうちキャッシュし「キャッシュ使用 (HEAD sha)」と表示)、記録時 ok だったテストが今 ok でない(FAILED / 消失)と「回帰ベースライン: 退行」として列挙し Violation にする。記録なしは「未設定」(従来の終了コード)、未完了の要件があると「未実行 (未完了の要件あり)」。再実行不能・タイムアウト・解析不能・同名の ok/FAILED 混在・`test result:` 行の N+M+K 総和と解析行数の不一致・stale(再批准後の古い記録)・壊れた記録・HEAD 移動は判定不能(Undetermined、report exit 2)。CMD はモデルが渡すので偽の合格行は検出しない(自己申告・未強制。report に CMD を逐語で出して事後確認)。未批准 target では拒否され、gate の事前許可リストにも載せない | 0 記録 / 1 拒否(未批准・HEAD が ratified HEAD でない・dirty・空 CMD) / 2 判定不能(何も書かない) |
| `fde report [TARGET]` | 人間向けの一覧(未批准でも `ratification: UNRATIFIED` を出力。批准時 HEAD と clean/dirty、現在の HEAD、要件ごとの各記録の種類・HEAD・clean/dirty を含む。完了した**委任批准**の target には末尾に `最終確認: 待ち (理由)` または `最終確認: 済`〈S6。「最終確認(S6)」節。終了コードは変えない〉) | 0 完了(批准済みかつ全要件が RED→GREEN)/ 1 未完了(未批准〈未登録・批准後の spec 変更を含む〉、または unresolved・unmeasured・PASS のみの要件がある。理由を stderr に出す)/ 2 判定不能(store・spec・ledger が読めない・壊れている・不整合、要件ゼロ、「HEAD の来歴」規則を満たさない・判定できない、stdout へ書けない) |
| `fde deliver [TARGET] --out DIR` | 顧客に渡す文書 4 点 `test-spec.md`(テスト仕様書)・`test-report.md`(試験成績書)・`traceability.csv`(トレーサビリティ表。8 列、引き継ぎ記録があるときだけ `引き継ぎ` 列が入り 9 列)・`questions.md`(置いた前提と根拠)を既存の DIR に書く(A4。仕様: `docs/specs/fde-deliver.toml`)。**`fde report` が 0** で、委任批准の target では **`最終確認: 済`**、現在の epoch の各要件の「RED を記録した CMD ごとの最後の GREEN」が **dirty でなく**、deliver 時点の target 作業ツリーが dirty でない(未追跡ファイルを含む)ときだけ書く。DIR は target と fde の state dir の外(symlink・`..` は解決して判定)。既存の同名ファイルが生成内容と同じならそのまま、違う・symlink・通常ファイル以外なら何も書かない(`--force` は無い)。証跡 ID は `EV-<n>`(ledger の n 番目の記録)・`SPEC-<fingerprint 先頭 12 桁>[-要件ID[-A<n>]]`・40 桁のコミット。コマンドと spec の文は信頼できない入力として、伏せ字(既知の形式のみ・完全ではない)→制御文字の可視化→形式ごとのエスケープを通す。同じ入力からは同じバイト列。成功時の stdout は書いた 4 パス。`--out` は必須 | 0 書いた / 1 拒否(未完了・最終確認待ち・dirty な GREEN・dirty な作業ツリー・DIR が不適切・衝突。stderr は `fde deliver:` + 理由)/ 2 判定不能(ledger・登録・批准記録・spec・accept-answer が読めない、git が dirty を答えられない、`--out` 無し等。同じ接頭辞)。exit 0 以外では何も書かず stdout も空。target と state は書き換えない |
| `fde run next [TARGET]` | 次の phase を JSON 1 個で出力(R3 / N6)。`{"phase": P, "requirements": [{"id", "phase"}]}`、P は `begin`(未登録)/ `ratify`(未批准、または批准後に spec が変わった)/ `red`(RED が無い。PASS のみを含む)/ `green`(RED のみ)/ `report`(RED→GREEN)。全体の phase は要件の phase のうち最も手前のもの。`report` は `fde evidence verify` が 0 のときだけ。`begin` / `ratify` の `requirements` は空 | 0 phase を判定した / 2 判定不能(ledger 破損・履歴規則・要件ゼロ等。phase は出さない)。読み取り専用で、未批准の間も gate が許可する |
| `fde run classify --req ID --exit-code N --output-file F [TARGET]` | 失敗した `fde evidence` の出力(N = その終了コード、F = その stdout+stderr を採取したファイル)を分類して JSON 1 個で出力。`class`(env / spec / impl / harness / undetermined)・`action`・`pattern_id`・`matched_line`(F の行の逐語)・`count`、harness のときは `revise_target`。評価順は env-not-ready 接頭辞 → spec-signal → harness → exit 2 で接頭辞無しは undetermined → impl パターン(転送された CMD 出力の行だけ)→ undetermined。同一シグネチャ(req, class, pattern_id, exit code)の連続 3 回で `shrink`。undetermined は `ask`(shrink しない) | 0 分類した(undetermined を含む)/ 2 入力が使えない・カウンタを読み書きできない(class は出さない)。カウンタは state dir の `classify-streak.json`(成功の記録・再批准・別シグネチャでリセット)。state を書くので gate は許可しない |
| `fde run classify --success --req ID [TARGET]` | ID のカウンタをリセットする(`fde evidence green|pass` の成功でも自動でリセットされる) | 0 / 2 |

- exit 2 は常に「判定不能」(gate では deny)で、pass ではない。受け取ったら止めて人間に聞く。
- 非 0 終了では必ず stderr に理由が出る。引数エラー(clap)も exit 2。
- **`fde report` の終了コードは「批准済みかつ全要件が RED→GREEN で検証済みか」の判定である**(2026-11-03 のユーザー裁定:
  「Exit 0 only when it is ratified and every requirement is verified RED→GREEN」)。一覧は従来どおり全ケースで stdout に
  出る(未批准なら `ratification: UNRATIFIED` / `evidence: not evaluated`)。exit 0 は批准済みかつ全要件が RED→GREEN の
  ときだけ。未批准(未登録・未批准・批准後の spec 変更)や、unresolved・unmeasured・PASS のみの要件があれば exit 1 で、
  理由(未批准の理由、または該当要件)を stderr に出す。
- **PASS のみの要件は完了ではない**(2026-11-04 のユーザー裁定)。`fde evidence pass` は従来どおり PASS を記録する
  が、それだけでは要件を完了にしない。完了は RED の後の GREEN だけ(PASS → RED → GREEN も完了)。verify も report
  も PASS のみの要件を 1 とし、stderr に `<ID> (PASS only, never RED then GREEN)` と出す。report の
  `complete: N of M` 行も RED→GREEN の要件だけを数える。
- **`fde evidence verify` との違い**: 違いは未批准の扱いだけ。verify は未批准を 2(判定不能)と答え、report は
  1(`fde status` と同じく「否と判定済み」)と答える。批准済みの target では両者の 0 / 1 は一致する。
- `evidence` の拒否(1)の条件: 未批准(批准後の spec 変更を含む)、ID が批准 spec に無い、同じ ID・同じ CMD の
  RED が無い GREEN、RED 後の PASS、CMD の終了ステータスが種類と矛盾(RED は非 0、GREEN / PASS は 0 が必要)。
  判定不能(2)の条件: store・spec・ledger が読めない・壊れている、現在の fingerprint で `ratified_head` を持たない
  記録がある、HEAD を記録していない旧形式の批准(再批准が必要)、
  現在の HEAD が批准時 HEAD の子孫(または同一)でない・比較できない(両コミットを stderr に出す)、HEAD・dirty が
  判定できない、CMD がシグナルで終了・タイムアウト(1 時間)・起動失敗・126/127 で終了、**CMD の実行中に HEAD が
  変わった**(後退・前進〈新しい子孫コミット〉・その他どんな変化も。CMD 後に HEAD を観測できない場合を含む。終了
  ステータスより先に判定するので、RED の CMD が非 0 で終わっても 2。前後のコミットを stderr に出す)。いずれも何も
  記録しない。

### HEAD の来歴(forward history のみ)

- `fde ratify` は target の HEAD(`git rev-parse --verify HEAD`、40 桁小文字 hex)と dirty(`git status --porcelain`
  が何か出力したか。未追跡ファイルは含み、ignore されたファイルは含まない)を `ratification.json` に記録する。
- `fde evidence red|green|pass` の各記録も、CMD を実行する**直前**に観測した HEAD と dirty を持つ。さらに記録時点の
  批准時 HEAD を `ratified_head` として持つ(証跡の **epoch**)。
- **数えられる記録**は、fingerprint が現在の批准 fingerprint と一致し、**かつ** `ratified_head` が現在の批准時 HEAD と
  一致するものだけ。それ以外は **stale**(ディスクには残るが、記録時の前提条件・verify・report のすべてで無視され、
  report の `ignored:` 行で件数が出る)。
- したがって**再批准は新しい証跡 epoch を始める**: 別の HEAD で再批准すると以前の記録は残るが無視され、要件は
  unmeasured(1)に戻るので、RED / GREEN / PASS を記録し直す。reset 等で批准した履歴から外れたとき(2)の回復は、
  人間が現在の HEAD で再批准すること。**前進したコミットで再批准した場合も以前の証跡は判定から外れる**ことに注意。
  同じ HEAD での再批准では epoch は変わらず、記録は数えられ続ける。この「再批准は以前の証跡を捨てる」挙動は
  2026-11-04 のユーザー裁定で現状維持と決まった。
- **例外: spec のバイトが変わった再批准**(spec fde-change、人間の裁定 「失敗の記録だけ引き継ぐ」)。要件ごとの fingerprint
  (要件の表全体 + `[spec] id` + その要件が依存する `assumptions` の表〈`assumptions = [...]` で宣言、無ければ全仮定〉の SHA-256)を
  前回の批准と比べ、変わっていない要件が残り、かつ 1 つ以上の要件が変更・追加・削除されたときだけ、変わっていない要件の
  **RED** を新しい epoch へ引き継ぐ(RED の head H が、前回の批准 HEAD ≤ H ≤ 今回の批准 HEAD を満たすものだけ。台帳は書き換えず、
  引き継いだ台帳位置を `ratification.json` の `carried` に書く)。GREEN / PASS は引き継がず、同じ CMD の GREEN を現在のコードで
  取り直す。判定できないもの(前回の批准が読めない・fingerprint が無い/不正・新しい spec が読めない・履歴の比較に失敗)は
  変更扱い(`fde ratify` は `changed (cannot decide: 理由)` と出力)。コメント・空行・順序だけの変更は同じ spec の再批准と
  同じ(全記録が外れる)。`fde report` は引き継いだ記録の位置・元の批准 fingerprint・変更/追加/削除された要件を出し、
  `fde deliver` は同じ EV ID のまま「引き継ぎ」の印を付ける。最終確認は引き継がれず `待ち` に戻る。
- **CMD は HEAD を動かしてはならない**(2026-11-04 のユーザー裁定)。`evidence red|green|pass` は CMD の直前に観測した
  HEAD を CMD の終了直後(終了ステータスの判定より前)にもう一度観測し、読めない・少しでも違う(後退・前進・その他)
  なら 2 で何も記録しない。前進・観測不能も拒否することは 2026-11-05 のユーザー裁定で承認された: 記録の HEAD が CMD の結果が
  属する tree を表さなくなり、また CMD が自分で修正をコミットすれば R ≤ H ≤ C の規則を満たせてしまうため。
- R = 批准時 HEAD、C = 現在の HEAD、H = 数えられる(現在の epoch の)各記録の HEAD とする。
  - `evidence red|green|pass`: CMD 実行前に R が現在の HEAD の祖先または同一であること
    (`git merge-base --is-ancestor`)。祖先でない(reset・ブランチ切り替え・履歴の書き換え)か比較できなければ 2。
  - `evidence verify` / `report`: C が判定でき、R ≤ C、かつ数えられる全記録で R ≤ H ≤ C であること。
    1 つでも満たさない・比較できない(例: リポジトリに無いコミット)なら 2(pass / 完了とは言わない)。
- **dirty は記録・表示するが、それだけでは失格にしない**。ただし dirty な記録はコミットからは再現できない。
- HEAD を持たない旧形式の `ratification.json`(schema 1)は `fde status` では従来どおり読める(批准済みのまま)が、
  `evidence red|green|pass|verify` と `report` は再批准を求めて 2 になる。現在の fingerprint と一致するが
  `ratified_head` を持たない記録(旧版 fde が書いたもの。旧形式 ledger 由来を含む)は epoch を推測せず、それが
  ledger にある限り `evidence red|green|pass|verify` と `report` は 2(人間が ledger の扱いを決める。例: target の
  state を消して `fde begin` からやり直す)。

## `/fde` のフロー

`/fde [target-dir]`。詳細手順は `skills/fde/SKILL.md`。backlog のキューを回す `/fde:loop`（Stage 3 piece 13）は `skills/loop/SKILL.md`。

1. **把握**: target を読み、`file:line` の逐語引用付きで要件素材を state dir 側に書く。`specforge draft` で
   Spec IR TOML の下書きを作り、`fde begin` で登録する。
2. **批准**: 推定 spec を根拠とともに `AskUserQuestion` で人間に示す。自答しない(自律モードでも escalate)。
   明示的な承認があったときだけ、人間自身が `fde ratify` を実行する(モデルは実行しない)。`fde status` が 0 になるまで先へ進まない。spec を変えると批准は外れる。
3. **RED**: テスト agent が要件ごとにテストを書き、`fde evidence red` と `tdd red` で失敗を記録する。
   最初から通る要件は `fde evidence pass` で適合済みとして記録する。
4. **fix**: `condukt` / `condukt-loop` に実装を委譲する(テスト agent とは別)。target root に統合後、RED と同じ CMD で
   `fde evidence green`、`tdd green`、`tdd oracle`。
5. **報告**: `fde evidence verify`(全要件 RED→GREEN(回帰ガードは PASS でも可) のときだけ 0。PASS のみは完了に数えない)と `fde report`(批准済みかつ全要件 RED→GREEN(回帰ガードは PASS でも可) のときだけ 0)の
   終了コード、`fde report` の unresolved(RED のみで GREEN 無し)と unmeasured(証跡なし)、やっていないことを逐語で報告する。

### 停滞の検出(`fde run stall`、fde-t8)

`fde run stall [TARGET]` は、無人実行を見張る側が「止まっている target」を見つけるための読み取り専用のコマンド（検出と表示だけ。自動の再開と予算の上限は入れていない）。
未完了の target が停滞しているかを JSON `{"stalled", "reasons", "last_progress_at", "idle_limit_secs"}` で出し、終了コードは 0 = 停滞なし（完了済みも 0）/ 1 = 停滞あり / 2 = 判定不能。
停滞の種類は 2 つ。`idle` は、最後の進捗（登録時刻 `registered_at` と、現 epoch の evidence の RED・GREEN・PASS の `recorded_at` の最大値。取り込み記録と `recorded_at` の無い記録は数えない）から idle 上限を超えた状態。
`repeated_failure` は、`fde run classify` の連続失敗の記録が現 epoch のもので、回数が shrink の閾値に達した状態（記録は直近の 1 要件だけ）。
idle 上限は既定 3600 秒で、人間が target.toml の `[stall] idle_secs = N`（300〜86400 の整数）で変える。範囲外・整数でない・表でない値は判定不能（exit 2）で、既定値には倒さない。
未登録・台帳や streak 記録が壊れている・現在時刻が取れない・最後の進捗が未来・批准済みなのに epoch が決まらない、は判定不能であり、「停滞なし」に倒すことはない。
`fde report` は未完了の target に `停滞:` で始まる行（idle は経過分数、repeated_failure は要件と回数、判定不能は `停滞: 判定不能` と理由）を出し、`fde stop-gate` の block 理由にも同じ行を含める。終了コードは変わらない。
テスト専用の cargo feature `test-clock` のビルドでだけ、環境変数 `FDE_TEST_NOW`（unix 秒）が現在時刻を差し替える。既定のビルドはこの変数を読まない。

### run driver(`fde run next` / `fde run classify`、R3 / N6)

fde は agent を起動しない(仮定 A5)。phase / class / action を出すだけで、action に従うのは呼び出し側(skill)。

| action | class | やること |
|---|---|---|
| `retry` | env | `fde: env-not-ready:` — 環境を直して同じ `fde evidence` を再試行 |
| `add-assumption` | spec | `fde: spec-signal:`(spec パース不能・`--req` が spec 外・批准後の spec 変更)— spec に仮定を追加して人間に再批准を求める |
| `run-elsewhere` | env-mismatch | `fde: env-mismatch:`(要件が `platforms` で宣言した OS に今の OS が無い。CMD は実行されず何も記録されない)— 宣言した OS の環境で同じ `fde evidence` を実行する |
| `send-back-to-condukt` | impl | CMD 出力にコンパイルエラー / assertion 失敗 — condukt に差し戻して実装を直す |
| `file-backlog` | harness | `fde: harness:`(bwrap / sandbox-exec の preflight 失敗・private TMPDIR の作成失敗)— `revise_target` を添えて backlog に起票 |
| `shrink` | 任意 | 同じシグネチャが 3 回連続 — 問題を小さくする(要件・CMD を分割する) |
| `ask` | undetermined | 区切りが壊れている・接頭辞なしの exit 2・どのパターンにも合わない — 人間に聞く |

`fde evidence` は失敗時に固定接頭辞(`fde: spec-signal:` / `fde: harness:`。`fde: env-not-ready:` は既存)を stderr に出し、
終了コードが期待と食い違ったとき(RED が 0、GREEN / PASS が非 0)は CMD の stdout と stderr の末尾(最大 16KB)を
`fde: cmd-output-begin` / `fde: cmd-output-end` で囲み、全行を `fde: | ` 前置きで stderr に転送する。CMD が
`fde: harness: x` のような行を出しても `fde: | fde: harness: x` になるので、fde 自身の信号と区別される。

#### 回帰ガード `kind = "guard"`(fde-t15)

要件は任意キー `kind = "guard"` を持てる。有効値は文字列 `"guard"` だけで、キーが無い要件は通常の要件(`fde begin` / `fde intake` は `guard` 以外の値・文字列でない値を exit 2 で拒否し、何も登録しない。批准済み spec に不正な値があれば `report` / `evidence verify` / `evidence pass` も exit 2)。
`kind = "guard"` の要件は、現 epoch で数えられる PASS が 1 件以上あれば完了(RED→GREEN でも完了)。通常の要件は従来どおり RED→GREEN が要り、PASS のみは未完了のまま。guard 要件に RED を記録したあとは通常の RED→GREEN 規則で判定する(GREEN が無ければ unresolved)。`platforms` を宣言した guard の PASS は os 不明の記録を数えない。
`fde report` は guard 要件の行に `回帰ガード（PASS で完了）` と出し、`fde deliver` の test-report.md は guard を `回帰ガード` として挙げ、traceability.csv の末尾に `kind` 列(guard は `guard`、通常は空)を足し、完了レビュー entry にも guard の id を載せる。PASS のみで完了した guard の最後の PASS が dirty な作業ツリーで取られていれば `fde deliver` は exit 1。

guard にするのは、既に満たされている性質を回帰から守る要件だけ。新しい振る舞いを足す要件は通常の要件にして RED→GREEN を取る(失敗を先に確かめていない PASS は、新しい振る舞いが入ったことの証拠にならない)。

#### 起動して確かめる要件 `kind = "smoke"`(fde-t11)

要件は `kind = "smoke"` を持てる(`kind = "guard"` と並ぶ。それ以外の値は従来どおり判定不能で、`fde begin` / `fde intake` は exit 2)。smoke 要件の CMD は、サーバなどを裏で起動し、待ち、`curl` で確かめる 1 本のシェルコマンドで、**後片付けは fde がする**。完了は通常の要件と同じく RED→GREEN(PASS だけでは完了しない)。

```toml
[[requirement]]
id = "R2"
statement = "サーバが起動し /health が 200 を返す"
kind = "smoke"
timeout_secs = 60   # 任意。整数 1〜3600。無ければ 120
```

CMD の例: `./server & for i in $(seq 1 30); do curl -fsS localhost:8080/health && exit 0; sleep 1; done; exit 1`。

smoke 要件の CMD だけが次の枠で走る(smoke でない要件の扱いは変わらない)。
- 新しいプロセスグループで走り、Linux は加えて新しい PID 名前空間(bwrap の `--unshare-pid`)で走る。名前空間の最初のプロセスが終わると全プロセスが終わるので、`setsid` や二重 fork で抜けたプロセスも残らない。**macOS(sandbox-exec)ではプロセスグループまでで、`setsid` で抜けたプロセスは止められず検知もできない(既知の限界)。** docker など外のデーモンに起動を頼んだものは、どちらの OS でも止まらない。
- `timeout_secs`(既定 120 秒)が上限。CMD の開始から後片付けの終わりまでを単調時計で測り、超えたらグループ全体を止めて exit 2(判定不能、記録しない)。`timeout_secs` が範囲外・整数でない・smoke でない要件に書かれていると `fde begin` が exit 2。
- 直接の子(CMD のシェル)が終わったら、終了ステータスを確定してから、出力を読み切る前に残りを止める(SIGTERM、2 秒後に SIGKILL)。裏のプロセスが stdout を握っていても待たされない。止めたあとグループ(`kill(-pgid, 0)` が ESRCH)が空にならなければ exit 2 で記録しない。
- **GREEN は CMD が 0 で終わったことだけを示す。** 本当に起動したかは CMD の書き方に依る(fde は検査しない)。

アプリを作る課題(spec の `type: existing|new|legacy|web`)は、現 epoch で GREEN を持つ smoke 要件が 1 つ以上なければ `fde report` と `fde evidence verify` が完了にしない(exit 1。`fde run stall` は `smoke_missing` の停滞として示す)。`type: harness` と、type の無い spec は要求しない(type が無いときは `fde report` と完了レビュー entry に `起動確認: 課題の種類が無いので smoke を要求していない` と出す)。人間は target.toml の `[smoke] required = false` で外せる(モデルは target.toml を書けない。外すと report に `起動確認: 人間が外した (target.toml)`)。`[smoke]` の値が bool でない・未知のキーは判定不能(exit 2)。`fde report` は smoke 要件の行に `[smoke]` と印を付ける。

#### `platforms` と `not runnable here (environment)`(fde-t21 R1)

要件は任意キー `platforms = ["linux" | "macos", ...]` を持てる(空配列・未知の値・配列でない値は `fde begin` が exit 2 で拒否。
`begin` と `evidence` / `report` / `verify` は同じ読み取り関数を使う)。宣言した OS に今の OS が無いとき、
`fde evidence red|green|pass` はその要件の CMD を実行せず、何も記録せず、exit 2 で stderr の先頭に `fde: env-mismatch:` を出す
(`fde run classify` は class `env-mismatch` / action `run-elsewhere`)。`fde report`(stdout)と `fde evidence verify`(stderr)は、
RED→GREEN が揃っておらず今の OS で実行できない要件を `unmeasured` ではなく `not runnable here (environment)` の節に要件 ID と宣言 OS つきで挙げ、
完了には数えない(PASS のみの要件は従来どおり PASS のみ)。今の OS が linux / macos 以外・判定不能なら、`platforms` を持つ要件はすべて実行不能として扱う。
別 OS で取った記録は下の「別マシンの記録の合算」で取り込める(取り込まない限り not runnable のまま完了にならない)。

#### 別マシンの記録の合算(`fde evidence export` / `fde evidence import`、fde-t22)

`evidence.json` は schema 4 で、各記録は記録したマシンの OS(`os`、`std::env::consts::OS`)と記録時刻(`recorded_at`、unix 秒)を持つ。
schema 3 以前の記録は os 不明として読み、`fde report` の記録行に `os: unknown` と出す(読み込み時に補わない)。
`platforms` を宣言した要件では、os 不明の記録を完了に数えない。os / recorded_at / imported_from が schema 3 以前の ledger にあれば corrupt(exit 2)。

手順: 別 OS のマシンで記録 → `fde evidence export --out FILE [TARGET]` → ファイルを手元へ運ぶ → 手元で
`fde evidence import --file FILE [TARGET]`。運ぶ手段(コピー・共有ストレージなど)は fde の範囲外で、fde はファイルの内容だけを検査する。
export は批准済み target の現在の epoch の記録(前の epoch から引き継いだ RED は除く)を、書き出し元の os・ホスト名・fde の版・
spec fingerprint とともに JSON 1 ファイルへ書く。FILE は新規ファイル(`O_CREAT|O_EXCL`)で、target の中・state dir の中・既存・親なしは exit 1。
`cmd` は秘密らしい引数だけ `[REDACTED]` に置換し(パスは置換しない)、置換した記録は `cmd_redacted: true`。

import は全記録が検査を通ったときだけ全件を追記する(全件か無しか。排他ロックと原子的な書き換え)。取り込めるのは、
要件が `platforms` を宣言し、そこに今の OS が含まれない、つまり手元で実行できない要件の記録だけで、記録の os はその platforms に含まれ、今の OS と異なり、unknown でない必要がある。
spec fingerprint の一致、HEAD が批准時 HEAD 以降かつ現在の HEAD 以前であること、kind と exit_code の整合、author の存在と
GREEN/RED の分離、`cmd_redacted` でないこと、取り込み後の台帳が評価できることも検査する(重複は書き出し元ホスト名を含む鍵で除く)。
取り込んだ記録は `imported_from`(os・ホスト名・fde の版・書き出し元の ratified_head・ファイルの sha256)を持ち、ローカルの記録と同じ規則で完了判定に数える。

取り込んだ記録は自己申告である。fde は書き出し元での実行を確かめない(ファイルは偽造できる)ので、偽造の余地を「他の方法では取れない記録」に狭めたうえで、
`fde report` に「取り込んだ記録: N 件(自己申告。…)」と依存して完了した要件を、完了レビュー entry に件数・要件・書き出し元の os とホスト名を載せ、人間が事後にレビューする。
`fde deliver` の文書には「取り込み(OS: …)」とだけ書き、ホスト名は書かない。取り込んだ記録は証跡として数えるので、本人の `fde forget` はできない。
`fde gate` は単独の `fde evidence import` / `fde evidence export --out`(target と state dir の外)だけを許可し、連結・リダイレクトなどを含む呼び出しは拒否する。

#### `parallel`(並列に回せる要件)

`fde run next` の JSON は `phase`(最小の phase。見出し)・`requirements` に加えて `parallel` を持つ。
`parallel` は `{"red": [...], "green": [...]}` の 2 つのキーで、`red` は今 RED を取れる要件 ID、`green` は今 GREEN を取れる要件 ID
(どちらも spec の宣言順)。orchestrator はこの 2 つを「同時に起動してよい一覧」として読む。fde は agent を起動しない。
批准済みの要件集合がまだ無いとき(phase が `begin` / `ratify`)は、exit 0 で `parallel` は `{"red": [], "green": []}`(両方空)になる。
phase そのものが判定できないとき(例: ledger が読めない)は exit 2 で、`phase` も `parallel` も出さない(空配列を出さない: 空は「バッチにできる要件なし」と読まれるため)。
`parallel` が空でも納品可能とは限らない(dirty な GREEN は取り直しが要る。`fde report` で確認する)。fde は要件間の依存を知らない。

複数の `fde evidence` / `fde run classify` を同時に走らせてよいよう、state dir の `evidence.lock`(台帳の読み-更新-書き)と
`classify-streak.lock`(連続失敗の記録)を排他ロック(flock)で守る。ロックは CMD の実行中ではなく記録の更新だけを囲むので、CMD 自体は並行に走る。
ロックは最大 30 秒の有界待ちで、取れなければ判定不能(exit 2)になり何も記録しない。

## Ask の出し方と memory の規則(autonomy-enforce-1)

| コマンド | 内容 | 終了コード |
|---|---|---|
| `fde ask-gate` | PreToolUse(`AskUserQuestion`)。`(Recommended)` 付きで `[close-call: 理由]` も `[irreversible: …]` も無い質問、委任経路の `[push-grant …]` 質問を deny | 常に 0 |
| `fde memory-gate` | PreToolUse(`Write\|Edit\|MultiEdit`)。`<account home>/.claude/projects/*/memory/*.md`(MEMORY.md を除く)への `type: feedback`・`type` 無しの書き込みと、`type: feedback` ファイルの Edit を deny | 常に 0 |
| `fde decide --question Q --chosen C --alternatives A... --why W` | 自分で選んだ推奨を interventions の D レコードに記録し、記録先と id を出す | 0 / 1 空欄 / 2 記録できない |
| `fde pending add --question Q --need N [--options O...]` / `list` / `resolve <id> --answer A` | 保留の質問を state dir に積む(`--need` 必須)。`fde stop-gate` が、他が allow で background task が 0 件のとき、同じ一覧につき 1 回だけ block する | 0 / 1 拒否 / 2 判定不能 |

- 使い分け: 推奨がはっきりしていれば聞かずに `fde decide`。僅差は `[close-call: 理由]` 付きで `fde pending` に積んでまとめて聞く。
  不可能なら `--need` に必要なものを書いて止まる。戻せない操作は `[irreversible: …]` を付けて聞く。
- `ask-gate` と `memory-gate` は `fde gate` と同じく **fail-closed**: 読めない・形が違う payload（JSON でない・`tool_name` / `tool_input.questions` が無い等）と panic は、
  パース失敗を理由に述べた deny（CLAUDE.md §3: 判定不能は allow ではない）。`[fde-ratify ` 等の人間経路の
  質問は対象外。宣言の真偽は検査しない。
- 既知の抜け: Bash 経由の memory への書き込みは判定しない。

## gate(PreToolUse)

`hooks/hooks.json` で matcher `Bash|Edit|Write|MultiEdit|NotebookEdit` に `fde gate` を登録する。
`fde begin` 済みで未批准(または状態が判定不能)の target を「保護対象」とし、その範囲(登録された target
ディレクトリの root のみ)への編集を拒否する。target の repo の他の worktree は列挙も検査もしない
(`git worktree list` を走らせない。ユーザー裁定 2026-11-08: ゲートは他の worktree を見ない)。

- Edit 系: 対象パスを正規化し、保護範囲の中なら deny。
- Bash: 正規化した cwd が保護範囲の中、コマンド文字列が root のパスを文字列として含む、または
  コマンドの語を解決したパスが保護範囲の中なら deny。語は小さな保守的 lexer で切り出す: 引用符の外の空白(改行を
  含む)と `;&|()<>` で区切り(`>file` / `2>file` の `file` も 1 語)、シングルクォートは字義どおり、ダブルクォートは
  中身を保つ、バックスラッシュは次の 1 文字をエスケープする。先頭の `~` / `~/` は `$HOME` に展開し、`=` を含む語
  (`--opt=value`・`NAME=value`)は値の部分も 1 語として調べる。各語は payload の cwd(正規化後)に join して
  `canonical_lenient`(存在する最も近い祖先を正規化 = symlink を辿り、残りは字句的に適用)を通すので、
  `../proj/x`・`rm -rf proj`・target を指す symlink 経由の `link/x` も検出する。
  保護対象がある間、**解決できない語**があり、かつ保護範囲に触れると判明していなければ、その target について
  判定不能(deny)とし、理由に語そのものを含める。解決できない語: 引用符の外またはダブルクォート内の `$`・バッククォート、
  引用符の外の `*` `?` `[` `{`、末尾の孤立したバックスラッシュ、`~user` 形式、`HOME` が未設定・空のときの `~`。
  閉じていない引用符はコマンド全体を解決不能にする。語のパスの正規化が `NotFound` 以外のエラー(例: 通常ファイル
  `notes.txt` に対する `notes.txt/x`)で失敗した場合も判定不能(deny)。保護対象も消えた target も無い(未登録、
  または全部が存在して批准済み)ときは語を判定に使わない。
  **スコープ(N10、DESIGN-fde-autonomous-run.md の裁定)**: 上の判定不能 deny は target ごとに独立に、次の場合だけ
  適用する。(1) cwd が target の root の内側、(2) cwd が root の外でも、語が cwd に結び付けられない
  (絶対パス・`~`・`..`・先頭 `.` の glob・`=`・`~user`・`HOME` 未設定の `~`、正規化できないリテラル語)、
  または cwd 配下に閉じた glob をこの gate が展開しきれず、cwd 配下の symlink が root の内側へ解決される、
  もしくは走査を完了できない(上限超過・読み取り失敗・壊れた symlink・正規化失敗)。symlink の走査は cwd 配下を
  最大 20000 エントリ・深さ 32 まで(symlink 先のディレクトリは辿らない)。cwd を厳密に正規化できない(存在しない・
  相対)ときも deny のまま。root の内側へ確定的に解決される呼び出しは cwd に関係なく従来どおり deny。
  **限界**: `$VAR`・コマンド置換・ブレース展開など glob 以外の解決不能語は、cwd が root の外でも、固定接頭辞
  (最初の展開より前の文字列)が root の内側・祖先に重なりうるなら deny、先頭が展開の語は redirect 先または
  書き込み系コマンドの引数のときだけ deny する(判定不能は制限側)。固定接頭辞が root と無関係な絶対パス・
  cwd 配下に閉じた相対パスや、読み取り系コマンドの先頭展開語は allow。展開の中身が `..` や絶対パスを含む場合や、
  一覧外のコマンドによる書き込みは検出しない。実 state dir の保護にも同じ語判定を適用する。
  また symlink 走査は cwd 配下だけを見るので、`cd ..` で cwd の外へ出てから glob
  する呼び出しや、root の祖先ディレクトリを指す symlink は検出できない。
  例外(2026-11-03 のユーザー裁定): 状態が「未批准」の target に対しては、`fde status` / `fde report` /
  `fde begin` の**ちょうど 1 回の単独呼び出し**だけ allow する。判定は保守的な許可リストで、コマンド全体が
  英数字と `-_./=:,@+%` だけの語を空白/タブで区切ったもので、第 1 語がちょうど `fde`、第 2 語が
  `status` / `report` / `begin` のいずれか、以降の語が `ratify` を含まないときだけ通る(連結・リダイレクト・
  置換・引用符・環境変数の前置・パス指定の `fde`・ラッパーはすべて deny)。`fde ratify` は人間専用で、
  未批准の間は deny のまま。同じ条件(許可リスト文字のみ・単独呼び出し)で、**ちょうど**
  `hostaudit deps scan <target> [--json]` も allow する(リダイレクト・連結・追加引数・`hostaudit digest` は deny)。
  人間が AskUserQuestion で承認したら `fde ratify --by-ask [TARGET]` で批准する(`! fde ratify` を打たせない。2026-12-11 裁定)。状態が判定不能な target、Edit 系ツールにはこの例外は適用されない。
  例外(want 20ff0bb1): 同じく「未批准」の target では、閉じた許可リストの単独呼び出しと、それら同士だけのパイプ `|` も
  allow する(cwd が target 内でも、target を名指しても)。`fde status|report|run next|resolve|evidence verify`(TARGET は 1 つまで)、
  `ls cat head tail grep rg wc`
  (`rg` の `--pre`・`--pre-glob`・`--hostname-bin` は不可)。展開・入力を含むリダイレクト・`;`・`&&`・`||`・`&`・改行・サブシェルは不可。
  この許可リストに `git` は無い(2026-12-23 決定)。`git status|log|diff|show` は `.git/config` の外部コマンド
  (core.fsmonitor / diff.external / textconv / pager 等)を実行しうる。
- **state dir はモデルから書けない**(委任設定 `target.toml` の保護。`target` が登録されているかを問わず先に判定する):
  Edit / Write / MultiEdit / NotebookEdit の正規化パスが state dir の中、または Bash の cwd・語が state dir の中を指す・
  state dir のパスを含む、を deny する(Bash は読み書きを区別できないので読み取りも deny)。限界: `$VAR` や置換など
  gate が解決できない語は、ここでは判定しない(すべての repo のすべての Bash を止めてしまうため)。
- **例外(委任)**: ちょうど `fde ratify --delegated --verdict PATH`(4 語 + パス 1 語、安全文字のみ)は、その target の設定が
  `delegated-reversible` のときだけ許可される。連結・リダイレクト・置換・`--spec` 併用・`--delegated` 無し・`--verdict` 無しは deny。
  許可は条件の免除ではない(コマンド自身が全条件を再検査する)。
- **`fde forget` は、同一プロジェクトで「証跡ゼロ」か「`fde deliver` が納品文書を書き、完了レビューの entry が記録済み」のときだけ、モデルが単独で実行してよい**(2026-12-11 緩和、2026-12-12 拡張。批准済みでも可)。登録が (2) 証跡ゼロ(ledger の records と env-runs.json の runs が空/無し)、または `fde deliver` が納品文書を書き完了レビューの entry が記録済み(委任批准・全要件 RED→GREEN(回帰ガードは PASS でも可)。人間の `同意する` は要らない)で、かつ (3) 同一プロジェクト(呼び出し cwd が `fde begin` 時に記録した git top-level `registered_from` の下、またはそれと同じ git repo の任意の worktree〈main checkout・兄弟 worktree を含む。git の common dir が一致すること。git が答えられなければ別プロジェクト〉、または target 内)の条件が確定したときだけ、`fde forget` / `fde forget <安全な1語>`(連結・リダイレクト・置換・引用符・追加引数なし)を本人が実行できる。読めない・判定不能は拒否(`registered_from` 欠落は、証跡ゼロでは拒否、納品後(`fde deliver` とレビュー entry)では呼び出し cwd が target の root 内のときだけ許し、root の外からは拒否)。さらに未批准・証跡ゼロのまま 24 時間(`registered_at` から)を超えた登録は **失効**し、gate は守らず `fde status` は exit 1 で `失効` と出す(批准済み・証跡ありは失効しない。`registered_at` が欠落・型違い・未来なら失効させない)。例外以外は、登録 target が 1 つでもある間(消えた target を含む)、
  コマンドが `fde forget` を呼ぶ Bash は、どこで実行しても何を指しても deny する。判定は文字列ベースで保守的:
  空白(改行・タブを含む)と `;&|()<>` で語に分け、引用符とバックスラッシュを取り除いたうえで、`fde` または
  `/fde` で終わる語の直後の語が `forget` なら forget の呼び出しとして判定する(離れて現れるだけの grep の検索語などは対象外。引用符内に `fde forget` と並んで含まれるだけなら判定する)。
  納品後の `fde forget` は、完了レビューの entry を記録したうえで、`fde deliver`(納品しないと決めた場合はその決定)・commit・merge・push のあとの最後の手順として実行する(gate は納品を観測しない)。証跡あり・別プロジェクトなら(`fde deliver` 後を除く) AskUserQuestion で人間に聞く(質問文に `[fde-forget <state_key>]`、選択肢 `削除する`)。回答がちょうど `削除する` のとき `ask-record` hook が `forget-approval.json`(現登録の固有値に結び付く)を記録し、モデルが単独の `fde forget --by-ask [TARGET]` を実行すると消える(gate は常に許可)。人間に `!` コマンドを打たせるのは非常事態だけ。
- **消えた(gone)target**: 登録済み target の root が存在しない(`symlink_metadata` が `NotFound`)ことを
  観測したら、それは判定済みの事実として扱い、保護対象から外す(git の照会もしない)。無関係なパスの編集・全語を
  解決できる Bash は止めない。ただし元の場所は deny のまま: root の下を指す Edit 系パス(そのまま、または正規化後)、
  cwd が root の下にある Bash、root の文字列を含む Bash、解決した語(上記。cwd に字句的に join したもの、または
  `canonical_lenient` を通したもの)が root の下にある Bash は、`gone` と `fde forget <root>` を理由に含む deny に
  なる(上の `fde status|report|begin` の例外はここでも効く)。さらに、**解決できない語**(上記: `$`・バッククォート・
  安全でないグロブ(`..`・絶対パス・`~`・`=` を含む、またはドット始まりのグロブ成分を持つもの)・`{`・`~user`・`HOME` 未設定の `~`・孤立したバックスラッシュ・閉じていない引用符)を含む Bash、
  および語のパスの正規化が `NotFound` 以外のエラーで失敗した Bash は、元の場所を避けていると示せないので判定不能
  (deny)とし、理由に語と Ask 承認経路(`[fde-forget <state_key>]`・`削除する` → `fde forget --by-ask`)を含める(2026-11-04 のユーザー裁定)。bang コマンドは案内しない。
  root の stat が `NotFound` 以外のエラー(権限など)で失敗したら判定不能として、何に触れる呼び出しでも deny する。
- 空・壊れた payload、読めない state、壊れた登録(`fde forget` で消すまで)、matcher 外のツール(登録 target が
  ある場合)、panic はすべて deny。
- 登録 target が 1 つも無ければ、すべて allow(`fde forget` も含む)。

## 委任批准(`fde ratify --delegated`)

設計: `docs/DESIGN-fde-autonomous-run.md` 裁定 S4、および既定を委任に置き換えた**裁定 S6**。**既定は委任**(S4 の「既定は人間専用」は置き換え済み)。
人間が `ratify = "human"` と書くと人間専用に戻る。

target 設定 `<state_dir>/targets/<state_key>/target.toml`(target の外):

```toml
# (ファイルが無い、またはこのキーが無い = delegated-reversible)
ratify = "human"                  # この target は人間だけが批准する
ratify = "delegated-reversible"   # モデルが fde ratify --delegated を実行してよい(既定と同じ)
```

- **ファイルが無い、または `ratify` キーが無い**: `delegated-reversible`。
- **読めない**(IO エラー・ディレクトリ・UTF-8 でない・壊れたシンボリックリンク)・TOML として壊れている・未知の値や型
  (`"delegated"`、`1`、`true` など): **人間専用のまま**(制限側)。`fde ratify --delegated` は判定不能として何も書かない。
  「無い」と「読めない」は区別する(IO エラーを「無い」に畳まない。`delegate::ConfigRead`)。
- **人間の批准が有効なあいだ、`fde ratify --delegated` は拒否される**(上書きしない。失効後は可。`ratify = "human"` は常に不可)。
- **`fde forget` は `target.toml` を消さない**(人間の設定。消した場合の既定は委任になり、制限が外れるため)。残ったことは stderr に出る。
  `target.toml` だけのエントリは「未登録」として扱われる。再度 `fde begin` すると同じ設定が効く。
- **`fde ask-record` は `tool_input.questions` を持たない payload を何も記録しない**(批准・最終確認とも。確認できる呼び出しが無い)。
- そのほかの委任の条件(下の 1〜、linked worktree・別の検証者・未解決の指摘なし・blocking な仮定なし・閉じ込めの外の `allow_delegated`)と、
  gate が未批准 target への編集とモデルの state dir 書き込みを拒否することは変わらない。

**モデルはこのファイルを書けない**: gate が state dir 全体への Edit / Write / Bash の書き込み(語に state dir
を含む Bash は読み取りも)を拒否する(下の gate 節)。

### 最終確認(S6)

委任批准の target は、`fde report` が exit 0(批准済みかつ全要件 RED→GREEN(回帰ガードは PASS でも可))でも、人間が答えるまで report に
`最終確認: 待ち (理由...)` の行が出る(`済` は report が終わったときだけ。再批准で同意が無効になった未完了の report も `待ち` を出す。人間が批准した target には出ない)。
エージェントは AskUserQuestion で、質問文に `[fde-accept:<state_key>:<spec の sha256>]` を含め、承認の選択肢をちょうど `同意する` にして聞く。
`fde ask-record`(PostToolUse hook)が批准の承認と同じ検査(AskUserQuestion のみ・モデルが事前記入した answers は不可・
`tool_input.answers` が無い・空の payload でも transcript の証明が要る・回答の質問文が transcript の tool_use の質問と一致・
登録済みの state key・marker が批准済みの spec と一致)を通して `accept-answer.json` に記録し、`fde report` は `最終確認: 済` になる。

- **最後の答えが有効**: 後から `同意する` 以外を答えると `待ち` に戻る。
- 答えは時刻ではなく、**登録・批准記録(`ratification.json`)・evidence ledger の内容・コード**(SHA-256)に結び付く。コードとは HEAD と、
  コミット前で ignore されていない全ファイル(staged・unstaged・untracked)の内容。digest は `accept.rs` の 1 か所で、答えの時と report の時に
  同じ手順(git の終了ステータスを判定に使い、`--no-optional-locks` で target の index を触らない)で取る。再批准・spec 変更・新しい
  evidence 記録・コミット・ファイルの編集/追加の後は、以前の答えは無効で(元に戻せば有効に戻る)、もう一度聞く。git が答えられないときは `待ち`。
  ネストした repo / submodule の中身は digest に入らない(ディレクトリの印だけ)。読めない記録は `待ち`(理由つき)で、`済` にしない。
- **fde 自身は、同意の前の merge・push を止めない**(gate も report の終了コードも)。「同意の後にだけ merge・push する」は
  SKILL(`skills/fde/SKILL.md` の (f))がエージェントに与える指示であって、fde の仕組みではない。
  **納品文書の生成だけは止める**: `fde deliver` は委任批准の target で `最終確認: 済` でなければ exit 1 で何も書かない(読めない・壊れた記録は exit 2)。dirty な GREEN と dirty な作業ツリーも同じく拒否する。
- 途中の相談・不明点・判定不能を AskUserQuestion で聞くのは禁止ではない。

### 委任 push と事後レビュー(S7、2026-12-13)

ユーザー指示により、人間が `同意する` と答えるまで待つ最終確認(上の S6)は廃止される(裁定 S7、`docs/DESIGN-fde-autonomous-run.md`)。
処理は続け、人間は結果を**事後レビュー**する。S6 の節の記述のうち挙動が変わる部分は、spec `fde-delegate-all` が定義するコードに従う。

完了レビュー entry(`overwatch record-finding`、source `fde-deliver`、2026-12-13 ユーザー裁定 F20/F22。以下の epoch の定義・finding-id・状態ファイル名は裁定のもとで AI が決めた細部):

- 冪等キーは **spec fingerprint + 批准 epoch**。epoch は批准を取った target の HEAD(同じ spec バイト列を別の HEAD で批准し直すと証跡が全て外れる=新しい epoch で、2 つ目の entry を記録する)。同じ epoch では 1 件のまま。epoch の無い古い状態ファイルは「記録済み」に数えず、再度記録する(制限側)。
- 記録に失敗すると(overwatch の exit 非0・`recorded:false`・`recorded` キー無し・非 JSON)、`fde report` は本文を出力したうえで **exit 2**(0 にしない)。次の trigger で再試行する。
- 批准済みの委任 target で `fde report` が **未決(undetermined)の要件**で止まったときは、`stopped` と `undetermined` と要件 id を含む entry(finding-id `<fingerprint>:stopped`、状態ファイル `review-stopped.json`)を epoch ごとに 1 件記録する。終了コードは非0 のまま。

main への push の判断も AI に委任される。ただし push は元に戻せないので、機械判定を通ったときだけ grant が書かれる:

- `fde push-grant --delegated --verdict PATH <remote-url> <ref> <sha>` — verdict JSON(`decision`/`author`/`verifier`/`remote_url`/`ref`/`sha`/`rationale`/`findings`)の**形**を検査する。
  `decision` が `push` でない・`author` と `verifier` が同じ・未解決の finding がある・引数との不一致は exit 1(何も書かない)。読めない verdict や git が答えられないときは exit 2。
  `--delegated` なしの `fde push-grant` は exit 1。
- fde 自身が git の事実を確認する: `ref` は `refs/heads/main`、sha は `git rev-parse refs/heads/main` と一致し全ゼロでない(委任での削除は無い)、remote-tracking ref からの fast-forward。
- **push してよい remote は `<pw_dir>/.fde/push.toml` の `remotes = ["<repo url>", ...]` に書く**(URL は完全一致。prefix・host・正規化なし)。
  `push.toml` は gate の対象外で、**モデルが書ける**(2026-12-14 ユーザー裁定。モデルが remote を増やせることは承知のうえ)。
  push.toml が無い・`remotes` が無い・空のとき、委任 push は拒否される。`push.toml` に `push = "human"` と書いても委任 push は exit 1(人間専用)。
  キーが無ければ委任。読めない・未知の値は人間(制限側)。`push.toml` は通常ファイルで 64 KiB 以下でなければならず、
  symlink・FIFO などの非通常ファイル・64 KiB 超は判定不能として拒否される。
- **人間が確実に止めたいときは `<pw_dir>/.fde/push-human.toml` に `push = "human"` と書く**(人間が自分で作る。
  例: `printf 'push = "human"\n' > ~/.fde/push-human.toml`)。このファイルはモデルが書けない(gate が拒否する)ので、
  `push.toml` がどう書かれていても委任 push-grant は exit 1 になる。無ければ上書きなし。読めない・壊れている・通常ファイルでない・
  64 KiB 超は判定不能として拒否される。gate が保護するのは `<pw_dir>/.fde/push-grants` と `push-human.toml`(と state dir)で、
  `push.toml` だけが例外としてモデルに書ける。`push.toml` が保護領域への symlink・hardlink になっている書き込みは拒否される。
- grant を書く前に `overwatch record-finding` で review entry(source `fde-push`、verdict `unverified`)を記録する。`recorded == true` でなければ exit 2 で grant は書かれない。
- 検証者の別個性は **self-declared** で、fde は強制も観測もできない(verdict の形だけを見る)。review entry にもこの一文が載る。
- 委任 grant が定常的に出ると、60 minutes の A20 の窓が widen する(`docs/specs/push-grant.md`)。
- 人間の意見は `interventions record --kind O --note X [--ref ID]` で残す(O レコードを後続の判断に結ぶ配線は未実装)。

人間の AskUserQuestion による push の経路(`push を許可する`)は変わらず使える。delete・production・payment・external send・顧客への提出は、今までどおり人間に聞く。

## gate と納品まわりの追加挙動(fde-t16)

gate(PreToolUse)の通す範囲が 2 つ増えた。1 つめは、版や使い方を見るだけの `fde --version` / `-V` / `--help` / `-h` / `help` である。引数がその 1 語だけで、呼び出し名が PATH の `fde` か plugin bin の絶対パスのときに限り、未批准 target が登録されていても通る。`fde help ratify` のような追加の語、`;` での連結、リダイレクト、置換、`FOO=1` の前置は、これまでどおり拒否のまま。

2 つめは、未批准 target の中にいる cwd から外へ出る `cd` である。`cd /tmp` のように絶対パス 1 つだけを渡し、オプション・引用符・`.` / `..` の要素を含まず、パスが実在するディレクトリで、実体(symlink を解決した後)が登録済みのどの target・state dir・push-grants の下でもないときに通る。target を 2 つ登録していれば、片方の中から他方の中への `cd` は拒否される。Claude Code の EnterWorktree はセッション全体を別 worktree に隔離する操作であり、未批准 target から抜ける手段としては使えない。抜けるときは `cd` を使う。`cd /tmp` で repo の外に出ても、SendMessage は session-master の gate が判定し、`main` 宛てと自セッションの subagent(agentId)宛てなら通り(Allow)、それ以外は Deny される。

`fde deliver --out DIR` は、DIR が存在せず親だけがあるとき、DIR を 1 階層作る。作るのは「場所の検査(target と state dir の外か)」と文書の生成が済んだ後で、書き込みの直前。親も無い場合は何も作らず exit 1 を返し、stderr に `mkdir -p <DIR>` の形で作り方を出す。DIR を作った後に書き込みが失敗した場合と衝突した場合は、書いたファイルと自分が作った空の DIR を消す。作ろうとした瞬間に DIR が現れていた(競合・dangling symlink)場合は exit 1 で、その DIR は消さない。

`fde evidence pass` と `red` に `--tdd-task` を付けた呼び出し(値が空文字でも)は、CMD を走らせる前に exit 1 で拒否し、台帳に何も足さない。tdd の oracle の確認対象は green の記録だけなので、`--tdd-task` を受け付けるのは `fde evidence green` に限る。

記録ファイル(evidence の台帳・registration・ratification・ask の承認・env の実行記録・owner)の schema が、この fde の読める最大値を超えているとき、エラー文に「この fde(版 X)は記録より古い」ことと、rollout の直後なら `/reload-plugins` を実行することが加わる。結果は従来どおり判定不能(exit 2 / deny / block)で、旧い schema・壊れた記録・空の owner には加わらない。

deliver は `--out` の 4 点に加え、target root の `docs/specs/fde/<spec-id>/`(`<spec-id>` は批准 spec の `[spec] id`)にも `spec.toml`(批准 spec と同じバイト列)・`traceability.csv`(DIR のものと同じバイト列)、委任批准なら `verdict.json`(批准に使った verdict と同じバイト列)を書く。他の repo には書かず、commit もしないので、deliver 後にそれを commit して merge する(順序は deliver → commit → merge → push-grant → push → forget)。そこに内容の違う既存ファイルがある・spec id が空か `/`・`\`・`..` を含むか `.` で始まる・途中が symlink や別の repo である場合は exit 1、書けなければ exit 2 で、どちらも DIR 側を含め何も残さない。同じ内容なら上書きせず成功する。commit 前の再実行では、未追跡のまま残るこの記録が今回書く内容とバイト一致する場合に限り dirty と数えない。

後始末の順序は、まず deliver で納品文書を出し、次に forget で登録を消し、最後に worktree を削除する。worktree を先に消すと登録 root が gone 扱いになり、forget に人間への Ask が要る。

## 未消化の要件の一覧(`fde spec pending`)

`fde spec pending [--root DIR]`(DIR を省くと cwd の git top-level)は、`DIR/docs/specs/fde/*/` の `spec.toml` の要件のうち、同じディレクトリの `traceability.csv` に「結果」が `合格` の行が無いものを、1 行 1 JSON `{"spec","req","reason":"no_green"}` で出す。回帰ガード(`kind` 列が `guard`)は `合格(失敗確認なし)` の行でも消化済み。`traceability.csv` が無い spec は全要件が `no_trace`。**ディレクトリのレイアウトは 2 種類を読む**(共有 resolver `spec_pending::resolve`、`fde spec refill` も同じ): A = `<dir>/spec.toml` + `<dir>/traceability.csv`(`fde record` の出力)、B = specforge + `fde deliver` の出力 `<dir>/specs/<dir名>.toml`(specforge は `specs/fde-<dir名>.toml` とも書く)+ `<dir>/deliver/traceability.csv`(`delivery/` 綴りも読む。無ければ `no_trace`)。spec ファイルが 2 つ以上ある(A と B の併存を含む)・両綴りの trace が併存する・どちらのレイアウトの spec も無いのに他のファイルがある(例: `specforge.toml`/`req.md` だけの書きかけ)場合は曖昧/判定不能で exit 2。中身が空のディレクトリだけは spec ディレクトリではないので読み飛ばす。`docs/specs/fde` が無ければ何も出さず exit 0。`spec.toml` が読めない・parse できない・要件が 1 つも無い・id が無いか重複する場合と、csv が壊れている場合は、何も出さず exit 2 で、stderr に spec ディレクトリ名を含む理由を出す。記録された試験の再実行はしない。

## 追跡前に実装済みの要件を閉じる(`fde spec close`)

`fde spec close <SPEC_DIR> --req <ID> --test <CMD> --red-rev <REV>` は、fde が追跡する前に実装された要件を閉じる。CMD は空白区切りの argv(shell なし)として repo(SPEC_DIR から見つけた git top-level)を cwd に HEAD で実行し、終了 0 でなければならない。REV は commit に解決でき HEAD の祖先(または HEAD 自身)でなければならない。要件 ID が spec にあることも要る。成功すると、同じディレクトリの `traceability.csv` に結果 `合格(履歴RED)`・CMD・HEAD の sha・解決した RED の sha(`証跡ID` 列に `履歴RED:<sha>`)・`fde deliver` と同じ要件 fingerprint(`change::fingerprints`)の行を 1 行追加する(同じ要件の以前の `合格(履歴RED)` 行は置き換える。一時ファイル + rename で原子的に書く)。`fde spec pending` はこの結果を met と数える。**RED は記録された主張であり観測ではない**(REV で CMD が落ちたことは検証しない。HEAD の作業ツリーが clean かも見ない)。拒否(CMD 失敗・REV 不正/祖先でない・未知の要件)は exit 1、判定不能(git・spec・csv が読めない、CMD を起動できない)は exit 2。どちらも何も書かない。

## wants の補充提案(`fde spec refill`、backlog e2b034b4)

`fde spec refill [--root DIR]` は loop の step 3-1b が `compass gap` の前に呼ぶ読み取り専用コマンド(何も書かない)。1 行 1 JSON を出す。判定の順:

1. `.backlog/wants.toml`(無ければ空)に status が `captured` / `specified` / `ready` の want がある → `{"action":"none","reason":"wants_nonempty"}`。`queued` / `done` / `dropped` 以外の status は判定不能(exit 2)。
2. 未消化の要件(`fde spec pending` と同じ判定)があり、まだ提案されていないもの → 要件ごとに `{"action":"want","spec":S,"req":R,"dod":D|null,"title":"S/R: <statement>"}`。`dod` は spec.toml の任意の先頭キー `dod = "<id>"`(無ければ null)。**重複抑止**: `queued` の want、または `want:<ID>` タグを持つ done / failed / cancelled でない `.backlog/tasks.toml` の task の title + notes に、トークン `S/R`(前後が `[A-Za-z0-9_.-]` でない)があれば、その要件は提案しない。全部が抑止されたら `{"action":"none","reason":"already_proposed"}`。
3. 未消化の要件が 0 のときだけ `.compass/goal.toml` を読み、どの spec の `dod` にも名指されていない `[[dod]]` ごとに `{"action":"spec","dod":D,"text":TEXT}`。goal.toml が無ければ `{"action":"none","reason":"no_goal_toml"}`。
4. どれも無ければ `{"action":"none","reason":"nothing_to_refill"}`。

決定できたら exit 0。wants.toml・tasks.toml・goal.toml・spec.toml・traceability.csv が読めない・parse できない場合(spec の `dod` が空・文字列でない場合も)は、何も出さず exit 2。

spec.toml の任意の先頭キー `dod = "<goal.toml の [[dod]] の id>"` は、その spec が満たす charter の完成定義項目を表す。`fde begin` / 批准・判定には影響せず、`fde spec refill` だけが読む。

## 版ずれの検出(`fde skew`、N11)

実行中のセッションの gate は起動時の版のままなので、途中で rollout しても新機能は効かない。`fde gate` は評価のたびに自分の版を呼び出し元セッションごとの `<state_dir>/gate-seen/<session id>.json`(`{"version","seen_at"}`)へ書く(書けなくても判定は変えない。stderr に出すだけ)。id は PreToolUse payload の `session_id`。payload が読めない・id が無い/空/ファイル名に使えない(先頭が `.`、200 バイト超、ASCII 英数字と `-` `_` `.` 以外を含む)・非空の `CLAUDE_CODE_SESSION_ID` と食い違うときは、どの marker も書かない。CLI が読むのは `CLAUDE_CODE_SESSION_ID` のセッションの marker だけで、別セッションの gate が何を記録しても判定は変わらない。旧形式の共通 `<state_dir>/gate-seen.json` は読まず、書かず、消さない。

- `fde skew [--require X.Y.Z]`(read-only): 自分のセッションの marker の版 >= 必要版(既定は CLI 自身の版)なら exit 0・stdout `fde: gate-version-ok: gate=<v> required=<r>`。未満・`CLAUDE_CODE_SESSION_ID` が無い/空/使えない(セッション外の端末を含む)・自分の marker 無し/壊れ/版なし・非 semver(`1.0.0-rc1` を含む)・state dir 解決不能は exit 2・stderr `fde: gate-version-skew: ...`(gate 版〈不明は `unknown`〉・必要版・「新しいセッションで実行すること」を明示)。数値 semver 比較。
- `fde ratify --delegated` は実行前に同じ検査(必要版=自分の版)を行い、skew なら何も批准せず exit 2。
- 未着手: 配備済み plugin の実体(ファイル)の確認。ここで見るのは gate が最後に記録した版だけ。

### `[env]` — 環境のライフサイクル(N4)

同じ `target.toml` に `[env]` を書くと、`fde evidence red|green|pass` が **CMD の前に** 環境を整える
(仕様: `docs/specs/fde-n456.toml` R1・A1〜A3)。特定ツールに依存しない `sh -c` のコマンド文字列:

```toml
[env]
reset = "docker compose down -v"   # 任意。最初に実行
up    = "docker compose up -d"     # 任意
ready = "curl -fsS localhost:8080" # 任意。成功するまでリトライ
ready_retries = 30                 # ready の最大試行回数(>= 1、既定 30)
ready_interval_secs = 2            # 失敗後の待ち(既定 2)
timeout_secs = 300                 # コマンド 1 つの上限時間(>= 1、既定 300)
```

- 順序は reset → up → ready。実行位置は evidence の前提検査(批准・要件・ledger 読み取り)の後、RED→GREEN 順序検査と HEAD/dirty 観測の前。
- env は**閉じ込めの外**で実行する(docker は bwrap の中で動かない)。そのため、閉じ込めの外の書き込みは fde の state dir にも届きうる。
- 失敗(非 0・シグナル・spawn 失敗・上限時間超過〈子プロセスのグループごと kill〉・ready のリトライ尽き・`[env]` のパース不能/型誤り/未知キー/`ready_retries < 1`)は
  CMD を実行せず ledger に何も記録せず **exit 2**、stderr に固定接頭辞 `fde: env-not-ready:`。`[env]` 無しの `target.toml`・`target.toml` 無しは従来どおり。
- 実行の記録(コマンド文字列と「閉じ込めの外で実行」)は ledger とは別に `<state>/targets/<key>/env-runs.json` に残る(ledger の schema は不変)。
  `fde report` は `env` 節に載せ、「閉じ込めの外の書き込みは fde の state dir にも届きうるため、ledger の完全性は fde が保証しない」と明記する。

### `[sandbox]` — 書き込み許可の追加と閉じ込めの外の検出(N5 / R4)

同じ `target.toml`(人間が書く)に `[sandbox]` を書ける。

```toml
[sandbox]
extra_write_paths = ["/abs/path"]   # evidence の CMD が書ける場所を足す(絶対パスのみ)
outside_commands  = ["kubectl"]     # 閉じ込めの外で書く語を足す(既定: docker / podman / docker-compose)
allow_delegated   = true            # 人間の許可(下記)
```

- `extra_write_paths`: Linux は bwrap の書き込み許可に、macOS は sandbox-exec profile に足す(**macOS 側はコンパイルのみで Linux では未検証。Mac のテスト対象**)。
  相対パスは exit 2。存在しないパスは黙って除外。正規化後に state dir・その祖先・その配下・それを指す symlink になるものは exit 2。いずれの違反も CMD を実行せず何も記録しない。
- **sandbox プロファイル**(`[sandbox] profiles = ["node", "python", "java"]`、fde-t10): evidence の CMD の書き込み許可に言語ごとのキャッシュを足す。
  使うプロファイルは**批准時に記録した sha のツリー**の root 直下のマーカーで決まる(作業ツリーや現在の HEAD は見ない。CMD が自分でマーカーを作る・commit して次の許可を広げることはできない)。
  node = `package.json`(`$npm_config_cache` か `~/.npm`、`$YARN_CACHE_FOLDER` か `~/.cache/yarn`、`~/.cache/pnpm`、`~/.local/share/pnpm/store`)、
  python = `pyproject.toml`・`requirements.txt`・`setup.py`・`setup.cfg`・`Pipfile`(`$PIP_CACHE_DIR` か `~/.cache/pip`、`$UV_CACHE_DIR` か `~/.cache/uv`、`~/.cache/pypoetry`)、
  java = `pom.xml`・`build.gradle(.kts)`・`settings.gradle(.kts)`(`~/.m2/repository`、`$GRADLE_USER_HOME` か `~/.gradle` の `caches` と `wrapper` だけ。`settings.xml`・`init.d`・`gradle.properties` には書けない)。
  `profiles` を書くとマーカー検出の代わりにそのリストを使い、`[]` で無効。未知の名前・配列でない値は exit 2。使ったプロファイルは CMD 実行前に stderr へ `fde: sandbox profiles: ...` と出す(台帳には残さない)。
  基準の HOME は環境変数ではなく**アカウントのホーム**(getpwuid)。sudo やコンテナで env の HOME が違うとツールが別の場所に書いて拒否されうるので、そのときは上の `extra_write_paths` で足す。
  既定の場所が無ければ fde が CMD の前に作る。env で指定された場所は作らず(無ければ許可から外す)、固定の許可リスト(上のキャッシュ場所)の外・state dir・push-grants・`~/.fde` に触れる場所・symlink で外へ出る場所は exit 2(CMD は実行されず何も記録されない)。
- `outside_commands` と既定語で **CMD テキスト**の語を検出し、記録に `confinement = "outside"`(検出)か `"undetected"`(未検出)を残す。
  `undetected` は「閉じ込めの内側」とは断言しない。**検出は CMD テキストの語による。間接的な呼び出し(docker を呼ぶスクリプト等)は検出しない。**
  語は英数字・`_`・`-`・`.` の連なりで比較する(`false # docker` も検出、`mydocker` は不検出)。
- ledger は schema 3。schema 2(`confinement` 無し)も読め、旧記録は `confinement` 無しのまま引き継ぐ。`fde report` は旧記録を「不明」と数え、inside/outside と断言しない。
- `fde report` は `confinement:` 行(outside / undetected / 不明 の件数)を常に出し、outside が 1 件でもあれば各件を「閉じ込めの外で書き込む」として挙げ、完全性の保証外である旨と検出範囲の文を添える。
- 読めない設定(不正な TOML・型誤り・未知キー・outside_commands の語が単語でない)は「設定無し」に倒さず、CMD を実行せず何も記録せず exit 2。
- **委任批准との整合(R4)**: `[env]` または `[sandbox].outside_commands`(空配列でもキーがあれば)を持つ target は `fde ratify --delegated` を拒否する(人間の批准とする)。
  許可は `[env].allow_delegated` / `[sandbox].allow_delegated` が**真偽値 true**のときだけ(両方あれば両方必要。文字列 `"true"`・整数は拒否)。
  委任批准された epoch では、既定語/`outside_commands` で outside になる CMD、または `[env]` を持つ target の evidence は、いずれかの `allow_delegated = true` が無ければ exit 2 で何も記録しない。

`fde ratify --delegated --verdict FILE [TARGET]` は、次が**すべて**成り立つときだけ記録する。1 つでも欠けると非 0 で何も書かない。

1. 設定が `delegated-reversible`(S6: ファイルが無い・キーが無いも含む。`human` は拒否 exit 1、読めない・不正は判定不能 exit 2)
2. target が登録済み(`fde begin` 済み)で、state dir が target の外
3. target が git の **linked worktree**(`.git` がファイル。`gitdir:` が `<common>/worktrees/<name>` を指し `commondir` を持つ)。
   `.git` がディレクトリなら拒否(1)、ファイルだが判定できない(壊れた `gitdir:`・submodule 等)なら判定不能(2)
4. verdict が target の外にあり、必須項目をすべて持ち、型が合う
5. spec(登録 spec)に `blocking = true` の `[[assumption]]` が無い。`[[assumption]]` は `statement`・`blocking`(必須)と
   `basis`・`reversible`(任意)を持つ。読めない・壊れた assumption は判定不能(2)で、「仮定なし」とは読まない
6. verdict の `decision` が `"ratify"`、`author` と `verifier` が非空で別、`rationale` が非空、`findings` が非空で
   全件解決済み(CONFIRMED / UNVERIFIED は非空の `resolution`、REFUTED は非空の `refutation_evidence`。各 finding は
   `id`・`claim`・`evidence_quote`・`status` が必須)

成功すると `ratification.json` に `delegated`(`delegated-reversible`)・`verifier`・`author`・`decision`・`rationale`・
`verdict_sha256`・`assumption_count` を残し、verdict を `ratify-verdict.json` に複製する(どちらも atomic write)。
`fde status` は `fde: ratified (delegated: ...)` を stdout に出し(人間の批准では何も出さない。終了コードは同じ 0)、
`fde report` は「grounds of ratification: DELEGATED」に仮定一覧・検証者の指摘・rationale・未解決事項を載せる
(保存した verdict が記録の sha256 と一致しないときは report が判定不能 2)。終了コードの意味(report 0 = 批准済みかつ全要件
RED→GREEN)は変わらない。人間の `fde ratify` は `ratify-verdict.json` を消す。


## state の配置

state dir は環境変数 `FDE_STATE_DIR`(設定済みかつ空でない場合)、それ以外は `~/.fde`。解決できなければ判定不能。

```
<state_dir>/targets/<state_key>/
  registration.json   {schema: 1, root, spec, repo}                       fde begin が書く(repo = git common dir)
  ratification.json   {schema: 2, spec, fingerprint, head, dirty[, delegated]} fde ratify が書く(`delegated` は委任批准のときだけ)
  ratify-verdict.json 受理した verdict の複製(委任批准のときだけ)             fde ratify --delegated が書く
  target.toml         {ratify = "human" | "delegated-reversible"}              **人間が書く**(無い・キー無し = delegated-reversible。S6)
  accept-answer.json  {schema: 1, accepted, fingerprint, registration, ratification, ledger, ...}  最終確認の最後の答え。fde ask-record が書く(S6)
  env-runs.json       {schema: 1, runs: [{kind, req, commands: [{phase, cmd}], confinement}]}  [env] を実行した evidence が追記
  evidence.json       {schema: 3, records: [{fingerprint, req, kind, cmd, exit_code, head, dirty, ratified_head, confinement}, ...]}  schema 2 も読める
                                                                          fde evidence red/green/pass が追記
```

- `head` / `ratified_head` は 40 桁小文字 hex のコミット ID、`dirty` は bool。
- 互換性: `registration.json` は `deny_unknown_fields` のため、旧バイナリ(0.1.56)は `repo` を含む新しい registration.json を読めず、fail-closed で deny になる(新旧バイナリを混在させない)。
- 旧形式: `ratification.json` の schema 1(`{schema, spec, fingerprint}`)は読めるが evidence 系では判定不能
  (上記)。`evidence.json` の schema 1(記録に `head` / `dirty` なし)も読め、次の追記で schema 2 として書き直される
  (旧記録は `head` なしのまま)。schema 2 で `ratified_head` を持たない記録(この変更以前の fde が書いたもの)も読める
  (扱いは上記)。未知の schema、schema 2 で `head` / `dirty` の片方だけを持つ記録、`head` / `dirty` なしで
  `ratified_head` を持つ記録は判定不能。

- いずれも一時ファイル + rename で原子的に書く。`fde begin` は既存の `ratification.json` を先に消す。
- `fde forget` は `target.toml`(人間の設定)を移動・改名・削除・作り直しのどれもしない。`target.toml` 以外の状態ファイルを
  すべて消し、`registration.json` を**最後**に消す。途中で失敗すると exit 2 で、そのとき `registration.json` はまだ残る
  (登録済みのまま。状態ファイルの一部だけが消えていることはある。批准が消えていれば未批准として扱われる)。
  `registration.json` が無いのに他の状態ファイルだけが残ることは無い。`.forgotten/` への rename は行わない。
- `fde begin` は登録の前に spec の中身を検査する(evidence の要件 ID 読み取り・delegate の `read_assumptions`・ask の `spec_items`
  を、後段が使うものそのままで呼ぶ)。どれかが拒否したら exit 2 で何も登録せず、既存の登録・批准・証跡・承認ファイルも変えない。
- ledger の各記録は記録時の批准 fingerprint と批准時 HEAD(`ratified_head`)を持ち、両方が現在の批准と一致する
  ものだけが判定に数えられる(上記「HEAD の来歴」)。
- 要件の状態: RED の CMD に同じ CMD の後続 GREEN が無ければ unresolved、GREEN(RED の後)があれば complete、
  PASS だけなら PASS のみ(complete ではない。2026-11-04 のユーザー裁定)、どれも無ければ unmeasured。
- specforge の config・要件素材・下書き spec も state dir 側(例: `<state_dir>/specforge/<state_key>/`)に置く。

## 制限

- 対象プラットフォームは Unix 系(WSL 含む)。Windows は対象外(上記「対象プラットフォーム」。制限ではなく対象範囲)。
- **gate の Bash 判定は語の解決まで**(上記 gate 節)。シェルの完全な構文解析はしない。次は**検出しない(未対応)**:
  alias・シェル関数・`PATH` 解決による別バイナリの実行(ただし `PATH=` / `PATH+=` の値に相対エントリ
  〔空・`.`・`./x`・`x/y`・`$x` 単独〕が入るコマンドは deny。`$VAR/…`・`${VAR}/…` で始まるエントリ〔`$PWD/target/debug`・`$VIRTUAL_ENV/bin` 等。実行時の値は通常絶対〕は相対とみなさない。`read PATH` などの代入や、コマンド外で既に相対エントリを
  含む PATH は見ない)。プログラムが実行時に組み立てるパス(パスを計算するスクリプトなど)。
  **コマンド内のディレクトリ移動は追う**(backlog 738d2e91): `cd` / `pushd`(`builtin cd`・`command cd`・`-L`/`-P`
  付き・引数なし=HOME・`$HOME`・`~` を含む)で動き得る cwd の集合を持ち、相対語はその全 cwd で判定する(`cd` は失敗し得るので移動前の
  cwd も残る=単調。`( )`・`{ }`・`` ` ``・ループ・関数を含むコマンドは全 cwd を全文に適用する)。`cd -`・`popd`・`cd $x`・
  CDPATH 経由・HOME 再代入後の `cd`/`~`・グロブ引数など cwd を計算できないものは cwd 不明になり、不明の間 deny するのは
  (a) リダイレクト出力(`>` `>>` `&>` `2>` …)の相対先(fd 複製・クローズ `>&N` `N>&M` `>&-` `N>&-` と `/dev/null` 等の絶対パスはパスではないので対象外。`>&file` のように数字でない語は bash がファイルへ書くので対象)、(b) 削除・書き込み・移動する動詞(`env`/`command`/`builtin`/`exec`/`nohup`/`time`/`timeout N`/`nice`/`stdbuf` は剥がして中身で判定する。`env -C`・`env -S`・`sudo` など未知の形は書き込み動詞扱い。`bash -c`/`sh -c` のリテラル payload は同じ規則で判定し、非リテラルは deny。ループ本体は文ごとに判定し、ループ変数が書き込み動詞のオペランドなら deny のまま。rm rmdir unlink mv cp ln install touch mkdir tee
  truncate dd chmod chown chgrp rsync scp shred tar zip unzip gzip xz patch ed vi vim nano xargs、`sed -i`、`perl -i`、`find -delete/-exec/-execdir/-ok/-okdir/-fprint*`、
  `-o`/`-O`/`-P` 付き curl・wget)の相対オペランド(オプション語と `--` は除く)、(c) cwd の中身を名指しせず書き換える git(`clean`〔`-n`/`--dry-run` かつ `-f`/`-x`/`-i` なしは除く〕 `rm` `mv` `checkout` `restore`
  `apply`〔`--check`/`--stat`/`--numstat`/`--summary` のみは除く〕、`reset --hard/--merge/--keep`、`stash`〔`list`/`show` 以外〕)と、子シェル・eval の既存規則、だけ。cargo・git add/commit/merge/status・npm・
  make・python3/bash のスクリプト実行・ls・cat などの語は書き込みパス判定にしない(R35-1)。`git add`/`git commit` の `$` 語(`-m "$MSG"` `$FILES`)と `cargo -p $c` の値は、cwd 不明の間は読み取り扱い(R36-2。cd が失敗して元の cwd で動く場合も同じ緩和になる既知の割り切り)。**残る穴**: `cargo fmt`・`make clean`・`npm ci`・`python3 -c` など、
  語に現れない形で cwd のファイルを書く・消すコマンドは、cwd 不明の間は見ない(判定不能でも deny しない既知の制限)。**追わないもの**: `source`/`.` したスクリプトや実行ファイルの中の `cd`、シンボリックリンクを
  跨ぐ `..`(字句的に結合する)、コマンド外で設定済みの CDPATH 以外の環境。
  引用符付き here-doc(`<<'X'` `<<"X"` `<<-'X'` `<<-"X"`)の本文は語として解決しない(fde-t14 R2。`<<-` は終端行の先頭タブを無視。終端行が無い場合は本文を外さない)。引用符無し here-doc の本文はコマンドの他の部分と同じく語として切り出される(本文中の `$` などで deny になりうる)。
  また保護対象または消えた target がある間は `$`・バッククォート・安全でないグロブ・`{`・`~user` を含む Bash は無関係な
  作業でも deny される(判定不能は制限側)。安全な相対グロブ(2026-12-07 ユーザー裁定)は gate が cwd で自分で展開し、
  マッチした全パスを canonicalize する。target に届くもの(symlink 経由を含む)が1つでもあれば deny、マッチ0件は
  リテラル扱い、展開不能(NotFound 以外の IO エラー等)は deny。
- **文字と展開が混ざった語は解析せず deny**(backlog cad33b1d・2026-12-24 ユーザー裁定)。書き込みうるコマンドの
  セグメント(ラッパーは剥がした後の判定)で、引数または here-string(`<<<`)の語が固定の文字 1 つ以上と展開
  (`$`・バッククォート・`$(...)`)の両方を含めば、語の形を問わず deny し、理由文で「文字で (literal に) 書く」と示す
  (例: `mkdir -p /tmp/build-$n`・`git commit -m "fix $msg"`・`curl -H "X: $t"`)。語全体が展開の語(`$F`・`"$MSG"`)、
  引用符外の glob と brace、リダイレクト先、書き込みでないセグメントはこの規則の対象外。`uniq`・`sort`・`split`・
  `csplit` も書き込みうるコマンドに含む。
- **変数の解決は「形」の allowlist でしか行わない**(backlog d09306e0)。`NAME=literal;` の置換・`for` 展開・
  `NAME=$(安全なコマンド)` の中和は、全 simple command のコマンド語が素のリテラル(`$`・引用符・`\`・グロブを含まない)で、
  かつ `[`..`]` の添字を持つ語・`$[`・`((`/`$((`・`[[`・算術を評価しうる組み込み(`let` `declare` `eval` `printf` `test` `[` ほか)
  が無いときだけ走る。外れたら `$` 語は未解決のまま(書き込み引数なら deny)。コマンド語そのものが展開(`$x`・`${e}al`・
  `$e"al"`・`$(...)`)のときは何が走るか分からないので、そのコマンドを deny する。子シェル(`bash|sh|zsh|dash|ksh|ash|mksh|fish ... -c PAYLOAD`、
  `env`/`command`/`nice`/`exec`/`time`/`xargs`/`sudo` 越しを含む)と `eval ARGS` は payload を同じ gate 論理で再帰判定する
  (深さ 3 まで。超過・payload が単一リテラル語でない・子シェルを走らせるコマンドに `BASH_ENV`/`ENV` がある場合は deny)。
  stdin から読む子シェル(R34-1: `-c` も script 引数も無い `bash`/`sh`/…。`env`/`sudo` 等の後ろも含む)は、上流が `echo`/`printf` のリテラル語(パイプ)または here-string のリテラルならその文字列を `-c` payload と同じ規則で判定し(`\n` を解釈した版も)、それ以外(`cat f | sh`、`< file`、非リテラルの here-string、クォート付き here-document、`\x` 等のバイト escape)は deny。引用なし here-document の本文は通常の語として判定される。`-n`(構文検査のみ)は対象外。
  **検出しない(未対応)**: `-c` を伴わない子シェルが読む **ファイル引数のスクリプト**(`bash script.sh`)の中身。
- **書き込み・削除オペランドのグロブ**(R35-3): 引用なしの `*` `?` `[` を含む語が state dir・その祖先・配下のどれかに一致しうるなら(cwd の取りうる各ディレクトリ〈`cd` 追跡〉で、state dir の絶対パスに対して成分ごとにパターン照合)deny する(`.fd?` `.fde*` `.*` `?fde` `../.fde/targets/k/*`)。cwd 不明の `cd` 後は state dir 末尾成分との一致で判定。先頭 `.` の規則: bash の `*` は `dotglob` 無しでは先頭の `.` に一致しないので `rm -rf *`・`rm *.o`・`rm -rf target/*` は許可のまま。先頭が `.`・`?`・`[` の成分は一致しうるとして保守的に扱い(実 bash の `?` は先頭 `.` に一致しないが `shopt` 一つで変わるため)、コマンドに `dotglob` があれば先頭 `*` も一致しうる。読み取り(`ls .fde*`)は従来どおり許可。`nocaseglob`・シンボリックリンク経由は対象外。
- **`unknown cd` 後の値語の緩和**(R37-1): `git add`/`git commit` の引数と `cargo -p/--package` の値で緩和されるのは単独の `$NAME`/`${NAME}` と二重引用符内の展開だけ。引用なしの `$(...)`・バッククォート・`$A$B` は word splitting で語が増えるため緩和しない(パス語として判定=deny)。
- **登録済み target を削除すると**、その target は「消えた(gone)」扱いになり、無関係な作業は止めなくなるが、
  (ただし per-repo: gone target は登録時に記録した repo〈git common dir〉と呼び出し側の repo〈Bash は cwd、Edit 系は
  パスの最寄りの既存祖先〉が**両方わかっていて異なる**場合に限り、判定対象から完全に外れる。別 repo から元のパスを
  直接指す呼び出しも allow になる〈2026-12-08 のユーザー裁定〉。片方でもわからなければ従来どおり対象に残り deny。
  旧版 0.1.56 が登録した記録には repo が無いので常に対象に残る)
  元の root の下(Edit 系のパス・Bash の cwd・root を文字列で含む Bash・解決した語が root の下にある Bash)は
  deny され続け、`fde status <root>` は 1(`gone`)を返す。state dir を消すのは人間の `fde forget <root>` で、
  モデルには許されない。消えた target がある間は、解決できない語(`$`・安全でないグロブなど)を含む Bash と、語のパスの
  正規化が `NotFound` 以外のエラー(例: 通常ファイル `notes.txt` に対する `notes.txt/x`)で失敗した Bash は、元の
  場所を避けていると示せないので判定不能(deny。理由に語と Ask 承認経路を含める。2026-11-04 のユーザー
  裁定)。無関係な作業でも `$` 等を使うと止まるので、`fde forget --by-ask` を Ask 承認で通す。元の root を指す dangling な symlink 経由の語(`link/x`、`link -> <消えた root>`)は、symlink の先が
  存在しないので辿れず検出しない。
- **壊れた登録**(読めない・パースできない `registration.json` など)がある間は、gate はすべてを deny する。
  Ask `削除する` のあと `fde forget --by-ask [TARGET]` で消すまで解除されない。
- **登録 root から `.git` を消して git repo でなくなった場合**も、同じ手順(`fde forget <root>` / Ask のあと `--by-ask`)で state を消せる
  (git が解決できないときは root の正規化パスで key を引く)。
- **HEAD は前進のみ許す**。批准後に HEAD を reset・別ブランチへ切り替え・履歴の書き換えをすると verify / report は 2。
  人間が現在の HEAD で再批准すると新しい epoch になり、以前の証跡はすべて無視される(記録し直しが要る)。前進した
  コミットでの再批准でも同じく以前の証跡は判定から外れる(2026-11-04 のユーザー裁定で現状維持)。`ratified_head`
  を持たない旧版の記録は epoch を推測しないため、再批准しても 2 のまま(ledger の扱いは人間が判断する)。
- **HEAD を動かす CMD の証跡は取れない**。CMD の実行中に HEAD が変わると(コミット・reset・checkout など、前進も
  含む)evidence は 2 で何も記録しない(2026-11-04 のユーザー裁定)。修正のコミットは CMD の外で行う。
  判定は CMD の**前と後の 2 点**の HEAD の比較だけである。CMD の途中で HEAD を動かして元に戻した場合
  (コミットしてから `reset --hard` で戻す、別ブランチへ checkout して戻る、など)は検出しない(未対応)。
- **dirty は失格条件ではない**。dirty な tree で取った証跡も数える(report に `dirty` と出る)が、その状態は
  コミットからは再現できない。
- SHA-256 object format の repo(64 桁のコミット ID)は HEAD を判定できないため、ratify・evidence は 2 になる。
- 同時に複数の記録が走っても記録は失われない: ledger の読み→前提確認→追記→atomic 書き込み(と成功後の streak
  リセット)は `<state_dir>/targets/<state_key>/evidence.lock`(flock、30 秒の上限つき)の下で行う。CMD の実行中は
  ロックを持たない。classify の streak は別ファイル `classify-streak.lock` で同様に守る(ロック順は `evidence.lock`
  → `classify-streak.lock`)。上限内に取れなければ Undetermined。
- `specforge draft` の再利用で target が変わらないことは stub agent で確認しただけで、実 LLM agent については未確認。

## 複数セッション(fde-multisession)

同じ target を複数の Claude セッションが同時に進めるための規則。セッション id は環境変数 `CLAUDE_CODE_SESSION_ID` から取る。

- **claim**: `fde run claim --req ID [TARGET]` で要件を 1 セッションが保持する。保持中の要件は他のセッションの `fde run next` に出ない。lease は保持者の heartbeat が切れると失効する。heartbeat が判定できない claim は「保持中」として扱う。解除は `fde run claim --release --req ID`、保持者が消えたときは所有者か session-master が `fde run claim --release --force --req ID` で外す。
- **evidence は保持者のみ**: 要件の `fde evidence red|green|pass` は claim の保持者のみが記録できる。
- **所有者**: `<state_dir>/targets/<key>/owner.json`(`{schema, owner, registered_session, handover_from?}`)。`fde begin` が registration.json より先に書く。`registration.json` には何も足さない(旧 gate が読めなくなるため)。セッション id が分からない `fde begin` は何も登録せず失敗する。`fde deliver` と `fde forget` は所有者か session-master のみ。
- **unowned (legacy registration)**: `owner.json` が無い登録は旧版の登録で、所有者なしとして従来どおり同じ project のどのセッションも deliver / forget できる。`fde report` は `owner: unowned (legacy registration)` と出す。`owner.json` が読めない・壊れている場合は所有者が判定できないので、所有者ゲートの操作はすべて拒否する。
- **引き継ぎ**: `fde run handover --to SESSION [TARGET]` は所有者か session-master が実行し、`owner.json` だけを書き換える(registration.json・fingerprint・既存の承認は変わらない)。人間の承認経由は `fde run handover --to SESSION --by-ask`(質問に `[fde-handover <state_key> <session>]` を含め、選択肢は `引き継ぐ`)。`fde forget --by-ask`(`削除する`)は所有者・master の生死に関わらず常に使える。`fde forget` は owner.json を最後に消す。
- **セッション横断バリア**: CMD の同時実行は `cmd-runs` を通じて直列化する。push は引き続き session-master 経由の master だけが行う。

- `flow-watch` は fde の `${CLAUDE_PLUGIN_ROOT}/bin/flow-watch` からも配布される(stage 3 piece 12)。flow 側のコピーは /flow が shim になるまで残る。
