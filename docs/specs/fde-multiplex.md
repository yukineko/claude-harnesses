# fde-multiplex — fde の多重化（複数の課題を同時に進め、Ask で全体を止めない）

- 状態: 実装済み・push 済み（backlog 0.3.198〜0.3.203、fde 0.1.331〜0.1.337。詳細と残課題は §11）。設計は 2026-12-22 ユーザー目標への応答。順序は「fdeの多重化、やりたいことリスト、MCPでの外部連携」の 1 番目
  （wants list は実装済み: `docs/specs/wants-list.md` §9）。
- 範囲外: MCP リモート連携（`docs/goals/remote-coordination-20261222.md`）。ここは **1 台のマシン内**の多重化だけ。
- この文書の「事実」は下の引用で観測したものだけ。観測していない部分は §6 に「未測定」と書く。

## 1. 問題と目標

ユーザー目標（2026-12-22・逐語）:

- 「fdeの多重化、やりたいことリスト、MCPでの外部連携の順番にしたい」
- 「多重なのかqueueなのかは判断して」
- 「fde動いてるから他の要望は受付しないのはやめたい」
- 「gateは止まってもいい、Askは処理したい、なにより止まらないことが大事。」
- 「並列性を2にできる?」

「止まらない」の操作的定義（テストで観測できる形）:

1. 課題 A が人間の答えを要する Ask に当たっても、課題 B・C の claim・実行・close は **1 サイクルも遅れない**。
2. 人間は**任意のセッション**から、溜まった Ask にまとめて答えられる。答えた時点で A は再開可能になる。
3. gate の block は止まってよい（ユーザー裁定）。止めてはならないのは「他の課題の仕事」である。
   gate の判定そのものを緩めない（CLAUDE.md §3 / §7）。

## 2. 観測: 既にあるもの

- 1 課題の流れ: `crates/fde/skills/loop/SKILL.md:164`「backlog next --claim --project "$PWD"」で claim し、
  `:116`「backlog driver register --session-id "$CLAUDE_CODE_SESSION_ID" --project "$PWD"」で在席を登録する。
- driver は既に非排他: `crates/backlog/src/driver.rs:11`「concurrent drivers pulling from the same queue are already guaranteed」
  （続きは disjoint tasks）。テストも `driver.rs:374`「two concurrent drivers must BOTH be registered (non-exclusive)」。
- claim は machine-global: `crates/backlog/src/claim_ledger.rs:1-2`「`backlog next --claim` mutually exclusive across CHECKOUTS」。
  lease は `crates/backlog/src/store.rs:1560` の `CLAIM_STALE_SECS = 3600`、`backlog driver heartbeat` が延命する（`claim_ledger.rs:88`）。
  claim 判定不能は `Undetermined`（非 0 終了・stdout 空）で、「空」と読まない（`claim_ledger.rs` の fail-closed 節）。
- stop-gate は多重 driver を想定済み: `crates/fde/src/p_driver/decide.rs:133` の `let own = format!("flow-{session}");`、
  `:135` の `Obs::Known(Holder::Run(r)) if r != own => Pending::Elsewhere(t, r)`。他 run の claim は自分の仕事に数えない。
- Ask は同期: `AskUserQuestion` は答えが返るまでそのセッションを止める。自律モードの `condukt policy answer --resolve` は
  auto / deny / reject / cancel に解決するが、escalate（exit 2）と `ratify = "human"` と §2「元に戻せない判断」は人間に残る
  （`SKILL.md:45-51`）。止まるのは**この残り**。
- Ask の記録は PostToolUse hook: `crates/fde/src/ask.rs:9`「marker `[fde-ratify <state_key> <fingerprint>]`」を含む質問の
  `tool_response.answers` が APPROVE_LABEL と**完全一致**したときだけ `ask-approval.json` を書く。ファイルが無い＝未承認（制限側）。
- main への統合は 1 箇所: `CLAUDE.md:271`「main の作業ツリーで許されるのは**統合（merge・conflict 解決）だけ**」、
  `CLAUDE.md:276`「同時編集を避けることがルールであり、conflict を避けることはルールではない。」
- push/rollout は直列: `crates/session-master/src/queue.rs:1-3`「The queue is serial: at most one item is `in_progress`」。
  `KINDS = ["push","rollout","merge","relay","other"]`。push の許諾は `docs/specs/push-grant.md` / `crates/fde/src/push_delegate.rs`
  （git の事実で機械判定）。
- 負荷の上限: `crates/parallelguard/src/load.rs:188` の `admission_limit_with` は subagent 同時起動数を動的に返し、
  測れなければ 1（`:186`「判定不能は制限側」）。低負荷では `u32::MAX`（`:190`）なので必ず `user_cap` と min を取る。condukt の worktree 並列は `crates/condukt/src/config.rs:50` の `max_parallel`（既定 4）。

## 3. 選択肢の比較

| | (a) 1 driver が N 課題を subagent で同時実行 | (b) N driver セッションが共有キューから claim | (c) hybrid |
|---|---|---|---|
| Ask の影響 | 親の `AskUserQuestion` が**セッションごと**止まる。subagent に Ask を持たせても親が中継するので同じ | 止まるのはその 1 セッションだけ。他は動く | (b) と同じ |
| 既存部品 | claim は 1 サイクル 1 件前提（`SKILL.md:164`）。N 件 claim・N 件の intake を 1 context で回す新設が要る | claim・driver 登録・stop-gate が既に多重 driver 対応（§2）。足りないのは park と slot 上限 | (b) + 課題内 condukt 並列 |
| context | 全課題が 1 context に積まれ rot が早い | 課題ごとに別 context | 同左 |
| §8 との整合 | 1 セッション内に複数 worktree。branch 帰属が 1 セッションに混ざる | 1 セッション = 1 worktree（既存の運用） | 同左 |
| 壊れ方 | 1 セッションの crash で全課題の lease が切れる | 1 セッションの crash は 1 課題だけ | 同左 |

**推奨: (b)**。多重ではなく queue ではなく、「queue（wants/backlog）を共有し、N セッションが消費する」形。
理由は観測した部品が既に (b) の形をしていること（claim ledger・非排他 driver・Elsewhere 判定）と、
Ask が同期である以上 Ask の影響範囲をセッション境界に閉じ込めるのが最小の変更であること。
(c) の「課題内の condukt 並列」は既存挙動なので禁止も拡張もしない（slot の外側に増やさない。§4 の上限に含める）。

並列度の上限の出所は 2 つの最小値: **`slots = min(user_cap, load_cap)`**。

- `user_cap`: ユーザー指定。初期値 **2**（「並列性を2にできる?」）。置き場は人間専用の設定（`target.toml` と同じ扱い。model は書けない）。
- `load_cap`: parallelguard の `admission_limit_with`（`load.rs:188`）。測れなければ 1。
- `parallelguard` は subagent 起動の gate であって driver セッション数の gate ではない。driver 数への写像は**未測定**（§6-U1）。

## 4. Ask の扱い — park して slot を次へ回す

原則: Ask は「課題の状態」にし、セッションの状態にしない。

### 4.1 状態 `awaiting-human`

- **派生状態**にする（`claimed` と同じ思想: `claim_ledger.rs:32`「The ledger is the ONLY place a claim lives」。tracked な
  `.backlog/tasks.toml` を park で汚さない。§8 の並行編集を増やさない）。
- 置き場: `~/.backlog/asks/<project-slug>/<ask-id>.json`（claim ledger と同じ project-identity。checkout の外）。
  内容: `task_id` / `question`（逐語）/ `options` / `fingerprint` / `session` / `worktree` / `branch` / `spec` /
  `created_at` / `status ∈ {open, answered}` / `answer`。
- `backlog next --claim` は **open な ask を持つ task を返さない**。`answered` を持つ task は新規課題より先に返す（再開優先）。

### 4.2 park の手順（driver 側）

1. 人間に残る Ask（§2 の 3 条件）に当たったら、`AskUserQuestion` を**呼ばず**、`backlog ask park --task <ID> --question-file <F>` を実行する。
   これは ask レコードを書き、**claim を解放**し（slot が空く）、作業中の worktree/branch/spec を記録する。
2. その課題の worktree は commit 済みで残す（捨てない。§8）。driver は 3-1 の次サイクルで次の課題を claim する。
3. park できない（ledger が書けない・ロック不能）なら**判定不能**として、その課題を `backlog fail` にせず claim を保持したまま
   報告して次サイクルで再試行する。Ask を黙って自答しない。

### 4.3 答え方（人間側・任意セッションから）

- 既存の `ask.rs` と同じ経路を一般化する: 質問文に `[mux-ask <ask-id> <fingerprint>]` marker を置いた `AskUserQuestion` を、
  **人間のセッション**（driver でないセッション）が出す。PostToolUse hook が答えが選択肢ラベルに**完全一致**したときだけ ask レコードを
  `answered` にする。一致しない・hook が読めない＝何も書かない＝`open` のまま（制限側）。
- 人間のセッションには SessionStart / UserPromptSubmit hook が「open な ask が N 件」と逐語の質問一覧を `additionalContext` で出す。
  同時に `overwatch review-queue` にも載せる（既存の人間レビュー窓口。`docs/repo-operations.md`）。
- **model が書ける CLI の `backlog ask answer` は作らない**。答えは hook が観測した tool_response 由来のものだけ（自己申告の禁止。
  CLAUDE.md §6）。人間が `!` で直接実行する経路だけ別途許す（model は gate が拒否）。

### 4.4 再開

`answered` の ask を持つ task が次の `backlog next --claim` で返り、claim した driver は ask レコードの worktree/branch/spec と
`answer` を読んで続ける。`fde intake` / state は課題の spec から再構成する（fde の state は target ごと: §6-U2 で衝突を測る）。
再開した課題が**また**人間の答えを要するなら、また park する（回数の上限は置かず、`backlog ask list` で見える）。

## 5. 共有状態の安全

| 資源 | 現状（観測） | 多重化での扱い |
|---|---|---|
| claim | machine-global ledger（§2）。二重 claim は起きない | slot 数の強制を足す: `driver register` が live driver 数（`driver.rs:80` `live_count`）≥ `slots` なら**登録せず stand-down**。数えられなければ登録しない（制限側） |
| lease | 3600 秒＋heartbeat | park は claim を明示解放。crash は lease 切れで他 driver が拾う（既存） |
| main への merge | main の作業ツリーは統合専用（`CLAUDE.md:271`）。merge は各セッションが行う | 統合を**マシン全体で 1 つずつ**にする merge ロック（`~/.backlog/locks/<slug>.merge`。`parallelguard/src/queue.rs` の ticket 方式か flock）。取れなければ待つ（`DEFAULT_TTL_SECS=90` の ticket と同じ考え）。判定不能は merge しない |
| push | `session-master` の master が直列処理（in_progress は 1 件） | member の push 依頼は queue に積む（既存）。push-grant は ref・sha・fast-forward を機械判定するので、**先行 push で HEAD が動いたら後続の grant は再検査で拒否**される（これは正しい）。後続は main を取り込み直して再依頼 |
| rollout | master が直列 | N 課題の merge が終わったあとに 1 回（バッチ）。課題ごとに回さない |
| version bump | plugin 触れば 3 ファイル lockstep（`CLAUDE.md` の禁忌ルール）。同じ plugin を 2 課題が bump すると 3 ファイルすべてで必ず conflict | 下記 5.1 |

### 5.1 version-bump の conflict の解決（提案）

- 課題側は**今のまま**各 commit で bump する（`check-version-bumped.py` を緩めない）。
- merge ロックの中で、3 ファイル（`Cargo.toml` / `.claude-plugin/plugin.json` / `.claude-plugin/marketplace.json` の当該エントリ）の
  conflict が **version 行だけ**なら、`max(ours, theirs)` の micro を +1 して 3 ファイルを揃える自動解決を行う（`backlog` の
  `merge_driver.rs` と同じ形の git merge driver。前例: version 行以外の差があれば非 0 で終了し `<ours>` を触らない＝人間に未解決で残す）。
- ロックで統合が直列なので「max + 1」は決定的。bump 後に `check-plugin-versions.py` / `check-version-bumped.py` を実行して緑を要求する。
- 却下した案: 「課題側は bump せず統合時に 1 回だけ bump」— pre-commit の bump-on-change ゲートを課題 commit で通せなくなり、
  ゲートを緩める方向になるため採らない。

## 6. stop-gate の変更

現状 `fde stop-gate` の P-driver は「`backlog next` の pending、自分の run の claim、wants の残り」を仕事と数える
（`crates/fde/src/p_driver/mod.rs:5-7`）。park を入れると次の罠が生じる:

- 罠 1: park した task は `backlog next` に返らず claim も解放済みなので、**仕事に数えられない**＝残りが ask だけのとき stop が通る。
  これは意図どおり（ドライバが答えを作れない以上 block しても進まない＝trap）。ただし**黙って終わらせない**:
  open ask が残る場合は `Outcome::Allow` の systemMessage に ask-id と質問を逐語で出す（UNCHECKED と同じく可視）。
- 罠 2: wants の `Remaining(n)`（`decide.rs` の `WantsState`）は park 中の want を**仕事に数えてはならない**（数えると永久 block）。
  park 中の want は別カウント `Parked(n)` にし、`Remaining` から除く。
- 罠 3: ask の store が読めない → 既存の wants と同じく**明示的な block ではなく**、`Undetermined`（UNCHECKED allow）に倒すのは
  誤り（沈黙は「問題なし」と読まれる）。ask store 不明は block + 理由（wants の Unknown と同じ扱い。`wants-list.md` §8-3 を踏襲）。
- driver が他 driver の park 解除を待つ機構は作らない。止まった driver は `backlog driver unregister` で在席を外し、
  人間が答えたあと `/fde:loop` を再起動すれば `answered` から再開する。

## 7. fail-closed 点と未測定の判断

fail-closed（判定不能は制限側）:

1. slot 数・live driver 数を数えられない → driver 登録しない（stand-down）。
2. `admission_limit` が測れない → 1。
3. ask ledger が書けない → park 失敗。claim 保持のまま報告し、課題を fail にも done にもしない。
4. hook が答えを読めない・ラベル不一致 → `open` のまま。
5. merge ロックが取れない・version 自動解決で非 version の差がある → merge しない・未解決のまま残す。
6. ask store が読めない → stop-gate は block（§6 罠 3）。

未測定（判断で決めた部分。D 記録に載せて事後確認する対象）:

- **U1** parallelguard の `admission_limit` を driver セッション数の上限へ写す係数。subagent 数の式であり、driver が実際に食う資源は測っていない。
  暫定: `slots = min(2, admission_limit)`。計測方法: 2 driver 同時実行中の PSI を `parallelguard` のサンプルで取る。
- **U2** 同一 target repo に 2 課題を同時に `fde intake` したとき `~/.fde` の state・barrier が衝突しないか。未観測（`state.rs` / `barrier.rs` を
  読んでいない）。最初のテスト（§8-T5）で測る。測るまで「同じ target は同時に 1 課題」を既定にする案が安全側。
- **U3** version 自動解決が marketplace.json の複数エントリを正しく扱うか。
- **U4** wants の park が `want` の状態遷移（`queued` のみ done 可。`wants-list.md` §3）とどう組むか。

## 8. 最初の RED テスト（テスト作者向け。小さい順。実装者は書かない: `CLAUDE.md` §2(a)）

- T1（backlog）`next --claim` は open な ask を持つ task を返さない。ask が `answered` なら新規 pending より先に返す。
- T2（backlog）`ask park` は claim を解放し ledger に 1 件書く。ledger が書けない（ディレクトリ不可）なら非 0・claim は残る。
- T3（backlog）同一 project で `driver register` を `slots=2` で 3 回呼ぶと 3 回目は登録されず非 0。live_count が数えられない設定でも登録されない。
- T4（fde stop-gate）own claim 0・pending 0・open ask 1 件のとき allow（systemMessage に ask-id と質問を含む）。ask store 破損なら block。
- T5（fde）同一 target に対する 2 つの `fde intake` を並行実行して state が壊れない（壊れるなら U2 の確定。RED が正しい）。
- T6（fde ask hook）`[mux-ask <id> <fp>]` を含む質問で、答えがラベルに完全一致→ `answered`、不一致・空・marker の fingerprint 違い→ 何も書かない。
- T7（merge）3 ファイルの version 行だけが conflict → max+1 で揃い、`check-plugin-versions.py` が緑。version 以外の差を含む conflict → 非 0・`<ours>` 無変更。
- T8（merge ロック）2 プロセスが同時に統合を試みると 1 つずつ。ロック判定不能なら merge しない。

## 9. 人間への質問（ゴールだけ・3 件）

1. 「並列性 2」は**上限**でよいか（負荷が高ければ 1 に下がってよい）、それとも常に 2 を目指すか。推奨: 上限（gate は止まってよい、の裁定と整合）。
2. 残りが全部「あなたの答え待ち」になったとき、ループは**終了して再起動を待つ**でよいか、**生きたまま待機して答えで自動再開**してほしいか。
   推奨: 終了（待機中の driver は slot を食い、context も腐る）。
3. 同じリポジトリ（この harness 自身）を触る課題を 2 つ**同時に**進めてよいか、触る plugin が重ならないものだけにするか。推奨: 重ならないものだけ（U2・U3 を測るまで）。

## 10. 人間の裁定（2026-12-22、AskUserQuestion）

1. 並列数: 「上限 2 (推奨)」 — `slots = min(2, load_cap)`。負荷が高ければ 1 に下がってよい。
2. 全部が答え待ち: 「終了する (推奨)」 — 待ちの質問を一覧で報告して driver を終了する。答えた後の再起動で再開。
3. 同時編集: 「触る plugin が重ならないものだけ (推奨)」 — 同じ plugin（crate）を触る 2 課題は直列。衝突テスト（§7 U2・U3）が通ったら広げる。

## 11. 実装状況と残課題（2026-12-22）

実装済み（push 済み）: backlog 0.3.198〜0.3.201（`ask park`、answered-first の claim 順、`driver_slots` 上限、
plain `next` が open ask の task を数えない・ask store 読めず→非 0）、fde 0.1.331〜0.1.332（stop-gate の open asks
一覧つき Allow・ask store Unknown→Block、`[mux-ask <id> <fp>]` 回答 hook）。

残課題（レビューで CONFIRMED / UNVERIFIED、後回し。CLAUDE.md §0）:
- ~~load_cap（parallelguard）未接続。上限は `driver_slots` のみ（cd72 F7）。~~ 解消: backlog 0.3.203（cb5d81e52）で
  driver 登録を `min(driver_slots, parallelguard の admission limit)`（下限 1、負荷が判定できなければ 1）に制限した
  （`crates/backlog/src/driver/slots.rs`、`tests/mux_load_cap.rs`。2026-12-22 に c7f397859 で 5/5 passed を確認）。
- テストの抜け: `--id` 拒否の文言、ask park の rollback、slot の自セッション除外（cd72 F5）。
- 回答 hook は表示された質問文と保存された質問の一致を見ない（marker の fp のみ）。人間のクリックが要るが、別の質問に marker を付けて見せれば記録されうる（b676 F4、UNVERIFIED）。
- ask store が読めないとき、fde の pending probe は Undetermined（既存の unchecked allow）に落ちる（682f F4、既存挙動）。
- `backlog_20261113_k4_shallow_clone_fix` が一時ディレクトリ名衝突で flaky（682f F5、既存）。
- 未着手: T5（同一 target への `fde intake` 並行）、T7（lockstep version 行だけの conflict を max+1 で解決）、T8（merge ロック）。

追記（2026-12-22、T7・T8 push 済み）: `scripts/resolve-version-conflict.py`（version 行だけの conflict を max+1 で解決。
marketplace は brace 深さで entry を特定、Cargo.lock は `[[package]]` block 単位）と `scripts/integrate-branch.py`
（`HARNESS_MERGE_LOCK` 既定 `~/.harness/merge.lock` のマシン全体ロック → `git merge --no-ff` → conflict なら resolver →
失敗は `merge --abort`）。残課題: SIGTERM でロックが残る（次回 stale reap で回復、e64e F1）、linked worktree から
実行するとその branch に merge する（main tree の強制なし、e64e F2）、commit 失敗分岐と想定外エラー exit のテスト欠如
（e64e F3）、実 hook 下での動作は未確認（e64e F5）、diff3 base の解釈・重複 plugins キー・BOM のテスト欠如（1f1a F5/F8）。
未着手: T5、および integrate-branch を merge 手順（skill / 運用）へ組み込むこと。

追記（2026-12-22、T5 push 済み・fde 0.1.337 rollout 済み）: U2 は実測で確定した（並行 `fde intake` が同一 target で
全員 exit 0 → 登録の重複・上書き。RED c4acf30d1）。修正 ecd604d28: target の state dir の `intake.lock` に flock を取り、
登録確認→claim→登録を 1 単位にした。負けた側は exit 1「already registered; nothing was claimed」、ロック判定不能は exit 2。
レビュー 847f で 80 ラウンド・N=8 の stress も通過。残課題（deferred）: claim 後・登録前に SIGKILL された場合の
claim 漏れ（既存挙動とみられる・未テスト、847f F5）、`TargetLock::drop` が空の state dir を消すことによる他 writer の
ENOENT 窓（未確認、847f F6）。
