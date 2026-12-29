**SessionStart** フックは、セッションが開いた瞬間に pending なタスクを context として注入する。

キューを自動で全件消化したいときは `/flow` を使うこと。

## サブコマンドを使うこと

- `add` — `--repro-test` のコミット済みテストが HEAD で落ちた時だけタスクを追加する。`origin` が GitHub なら、行を main へ merge してから issue を作る（push はしない。ユーザー裁定 2026-12-07）（下の「`add` は issue より先に行を main へ載せる」参照）。blastguard タスク（tag に `blastguard`、または title が大文字小文字を問わず `blastguard` で始まる）は `--tag fail-open`・`--tag false-positive`・`--tag test-hygiene`（赤い・古いテスト。2026-12-29 ユーザー裁定）の少なくとも 1 つが必須で、無ければ repro を走らせる前・gh/store へ書く前に非0終了で拒否する（ユーザー裁定 2026-11-14。週次指標 `scripts/blastguard-discovery-rate.py` の未分類を無くすため）
- `list` — store のタスク一覧: `--tag` / `--status`（`pending` / `done` / `failed` / `cancelled` / `claimed` / `ruled-deferred`（旧 `defer` が書いた legacy 行。新規には書かれない）、`claimed` は導出値、`open` は status ではない）/ `--json`。repo store では `--project` は絞り込みではなく **assertion**（下の「スコープ」参照）
- `next` — reproduced な repro を持つ pending タスクのうち最高優先度のものを JSON で出力する（`--claim` で予約）
  - `--claim` は払い出す前に候補の保存済み repro を HEAD で再実行する（下の「保留は無い」参照）。再現すれば払い出し、再現しない・実証されないなら**自動で cancel** して次の候補へ進み、再実行が完了したが判定不能（test target が手元に無い、0 件実行など）ならその候補だけを飛ばして（pending のまま、stderr に通知）次の候補へ進み、claim できる候補が残らなければ拒否する（非 0）。再実行が完了しなかった（タイムアウト、シグナルなど）なら即座に claim を拒否する（非 0、行は触らない）
- `done <id>` — タスクを**証拠付きで**完了マークする: `--test CMD --red-rev REV`（`--reason fixed|already-fixed|obsolete`）・`--doc-only COMMIT`・`--duplicate-of ID`。この 3 形式のちょうど 1 つが必要。素の `done <id>` は拒否される
  - **`done` は RED を実行しない**（ユーザー裁定 2026-11-08「backlog doneのRED実行はそもそも全面廃止でいい」）。一時 worktree も、HEAD テストファイルの上書きも、`--red-rev` での実行も無い。実行するのは HEAD での GREEN だけで、その終了ステータス・`<N> passed` 判定・判定不能時の拒否は従来どおり。`--red-rev` は依然必須で、commit に解決できない・HEAD の祖先でない場合は（ビルド無しで）拒否する。解決した rev は**主張された rev としてのみ** `closure.red` に `rev` / `executed = false` / `kind = "not-executed"` / `note`（裁定の引用）で記録され、`exit` は記録されない。この closure は「RED を検証済み」とは読めない: `audit-closures` は `green-only`、`list` は `closed:green` と表示する。`--red-overlay` は削除した（上書きそのものが無くなったため。渡すと usage エラー）。旧形式の closure（`exit` と `kind = "behavioural"` を持つ実測 RED）はそのまま読める。
  - **`--red-rev` の静的検査（ユーザー裁定 2026-12-28）**: CMD が指すテストファイル（`bash|sh` のスクリプト、`cargo test --test NAME` の `<dir>/tests/NAME.rs` または `<dir>/tests/NAME/main.rs`、pytest の `.py`）が REV の tree に存在しなければ拒否する（`git ls-tree`。RED は実行しない）。ファイルを特定できない CMD（`--lib`・名前フィルタのみ等）と git の判定不能も拒否（fail-closed）。
- `fail <id>` — タスクを失敗マークする (`--reason`)。再実行を 2 日先送りする
- `cancel <id> --reason R` — 「やらないと決めた」としてテスト無しで閉じ、`discard` closure として記録する
- `defer <id>` — **廃止**（ユーザー裁定 2026-11-13「保留はありえない実証されないならclose,実証されたらopen」）。常に非 0 で拒否し、何も書かない。保留状態は存在しない
- `recheck [--id ID]` — open 行（`pending` / `failed` / legacy `ruled-deferred`、生きた lease 中の行は除く）の保存済み repro を再実行して解決する: reproduced → open のまま（legacy `ruled-deferred` は `pending` に戻る）／ not-reproduced・not-demonstrated・repro 記録なし → 自動 cancel（`discard` closure に判定・cmd・rev・exit code・出力末尾を逐語記録し、mirror の issue を `cancel` と同じく close）／ undeterminable → 行は触らず stderr に名指しし、残りを処理した後に非 0 終了。行ごとに `<verdict>\t<action>\t<id>` を 1 行出力する
- `audit-closures` — 全終端行の closure 証拠を read-only で分類する（`--json`）。store は書かない
- `overlap` — キュー中のタスクを宣言された `touched_files` scope でグループ化する（advisory、未宣言は別に列挙）
- `edit <id>` — タスクの title / tags / notes / status を更新する。`--repro-test CMD` で pending タスクの repro を差し替える（「テストが無ければ起票しない」参照）。`--tag` か `--title` を与え、結果が `fail-open` / `false-positive` / `test-hygiene` のどれも持たない blastguard タスクになる edit は拒否され store は変わらない（`add` と同じ判定。`--notes` / `--status` だけの edit は未分類の legacy 行にも通る）
- `sync` — store を GitHub issue と突き合わせる（一方向・ローカル優先）。`--apply` なしでは報告のみ。`--only both` ではローカルで open の mirror 済み行の issue 状態を `gh issue view` で読み、リモートで closed なら reopen を plan する。`gh` の失敗・パース不能は「判定不能」として非0終了で報告する（「0 件」とはしない）。`--only both|create|close|body` で実行する arm を選ぶ。`--limit` は plan をそのタスク数に切り詰める
- `session-start` — SessionStart フック: pending タスクを context として注入する
- `install` / `uninstall` — `~/.claude/settings.json` の SessionStart フックを配線/除去する（standalone 用）
- `merge-driver` — task store 用の git merge driver（下記参照）
- `lock {acquire,release,status,heartbeat,probe}` — project ごとの排他ロック `~/.backlog/locks/<project-slug>.lock` を管理する。`probe` は保有者の進捗（git HEAD + transcript の伸び）を判定する。`stalled` の保有者だけが `acquire` で reap されうる。保有中（active でも heartbeat が stale でも）は保有セッション以外の `next --claim` が非 0 で拒否される。`CLAUDE_CODE_SESSION_ID` を持たない claim と、ロックファイルが読めないときの claim も拒否される
- `driver {register,heartbeat,unregister,status}` — project のキュー driver を排他せずに通知・観測する。`heartbeat` は自セッションの `next --claim` lease も更新する


### store 書き込みは linked worktree で

`add` / `done` / `fail` / `edit` / `cancel` / `recheck` / `sync --apply` は、store が git リポジトリの **primary（main）作業ツリー**内にある場合
**拒否**される（非 0 終了・何も書かない）。
linked worktree から実行すること。
git が checkout の種別を答えられない場合も `add` を拒否する。
`list` は primary でも動く。
`next --claim` も primary で許可され、`git status` は clean のまま。ただし候補の repro が再現しない（自動 cancel が必要な）場合、primary では store を書けないので claim を拒否し（非 0、何も書かない）、linked worktree から `next --claim` か `recheck --id` を実行するよう名指しする。
SessionStart フックは primary では requeue をスキップし、その旨を表示する。

### `add` は issue より先に行を main へ載せる

ユーザー裁定:「backlog addの時点で台帳も更新される。mainにいく、issueができる」。
`remote.origin.url` が GitHub で、store が linked worktree にあるとき、`add` は次の順で動く。

1. 行を worktree の store に書く（issue 欄はまだ空）。
2. primary 作業ツリーで checkout されている branch（通常 `main`）に行を載せる。
   その branch の store にこの行を加えた store ファイルだけを変える commit を作る。
   それを primary 作業ツリーから **merge** し（`git merge --no-ff`）、branch 上に行があることを確かめる。
   push はしない（ユーザー裁定 2026-12-07「backlog addのpushは禁止して」）。行は local の branch に残り、origin への push はユーザーが行う。
3. ここで初めて `gh issue create` を実行する。
4. issue ができたら番号と URL を行に記録する（`updated_at` は変えない）。
   その行をもう一度 merge し、main の行も issue 番号を持つようにする。

手順 2 が失敗したら、`add` は issue を**作らず**、理由を表示して非 0 終了する。
失敗には次が含まれる: primary 作業ツリーで merge が進行中（触らずに残す）、primary の branch が detached / unborn、merge の失敗・衝突。
行は worktree の store にだけ残る。
abort するのは `add` 自身の commit の merge が失敗したときだけ。
issue ができた後に手順 4 が失敗したら、`add` は非 0 終了し、その issue 番号を名指す。

`gh` が無い・失敗したときは、行は main に載ったまま `GitHub issue NOT created` を表示して 0 終了する。
あとで `backlog sync --apply` が mirror する。
GitHub 以外の remote では merge も issue 作成もしない。
git リポジトリの外にある store（checkout の外に固定したもの）は main へ載せず、issue は従来どおり作る。

プラグインの `hooks/hooks.json` が SessionStart フック（`backlog session-start`）を登録する。登録されたフックの timeout は 10 秒。`backlog install` は standalone（cargo）利用向けで、`SessionStart` グループを `~/.claude/settings.json` にマージする（冪等・所有権マーク付き）。`install` / `uninstall` は `--dry-run` で書き込まず結果だけ表示できる。

### 最小例を standalone（cargo）で実行すること

```sh
cargo install --path .
backlog add --title "Fix X" --project "$PWD" --priority p1 \
  --repro-test "bash tests/repro_fix_x.sh"                  # コミット済みテストが HEAD で落ちた時だけ起票
backlog list --status pending
backlog next                                                 # 次の項目をピック
backlog want add --title T [--notes N] [--priority p0|p1|p2]  # やりたいこと（repro 不要。.backlog/wants.toml、worktree から書く。docs/specs/wants-list.md）
backlog want list [--status S] / backlog want next           # 壊れた store は exit 2（空を返さない）
backlog want specify ID --criteria FILE | --untestable REASON  # captured -> specified（下書き保持・未採用）
backlog want ready ID --repro-test CMD                        # CMD が behavioural FAIL のときだけ ready（それ以外は exit 非0・無書込）
backlog want promote ID | --next                              # ready -> queued。通常の `backlog add --repro-test` 門を通す（p1 + want:ID タグ、冪等）。--next は `backlog next` が p2/空のときだけ 1 件
backlog want done ID / backlog want drop ID --reason R       # queued -> done / dropped（理由必須）。未知 ID は exit 2
backlog done <id> --test "cargo test -p x --test NAME" --red-rev <rev>  # 解決する（HEAD で GREEN を実測。REV は記録のみで RED は実行しないが、CMD が指すテストファイルが REV に存在しなければ拒否: 2026-12-28）
backlog done <id> --doc-only <commit>                        # または doc だけの祖先 commit
backlog done <id> --duplicate-of <id>                        # または重複
backlog fail <id> --reason "blocked"                         # 2 日先送りする（2 日後に pending へ戻る）
backlog cancel <id> --reason "やらないと決めた"               # やらないと決めて捨てる（終端、再キューしない、`discard` closure として記録、テスト不要）
backlog lock status                                          # project の排他ロックの保有者を確認
backlog install                                              # SessionStart フックを settings.json にマージ
backlog uninstall                                            # 再び除去する
```

> 補足: `backlog list` の status 語彙は `pending` であり `open` ではない。

### テストが無ければ起票しない

規則と根拠テストは [backlog スキルの「起票の基準」](skills/backlog/SKILL.md) を参照すること。

- **コミットできる RED の出し方（backlog b3e2bc7e）**: RED テストには
  `#[ignore = "backlog RED: ..."]` を付ける。`scripts/check-test-weakening.py` が新規テストファイルで
  新規 `#[ignore]` を免除するのは reason が `backlog` で始まる場合だけで、この形は下の id 書き戻しも
  認識する。`--repro-test "cargo test -p <crate> --test <file> -- --ignored"` で起票する。
  接頭辞 `backlog ` の無い旧来の RED reason も書き戻しは認識するが、gate が `ignore-added` で
  block するので新規テストには使わない。該当する `#[ignore]` が全く無ければ id 書き戻しは
  `error: ... no id-less #[ignore = "backlog RED..."] (or legacy "RED...") attribute in the file`
  で exit 1 になるが、**行は起票済みで取り消されない**（再 `add` しない）。
  書き戻しが「skipped」と静かに飛ばされるのは `pytest` / script の repro だけ（下記）。
- 起票に成功すると `add` は採番した id を、repro が `--test <file>` で名指したテストファイル
  （git 管理下の `tests/<file>.rs` か `tests/<file>/main.rs`。複数あれば `-p` の `Cargo.toml` の
  `name` で絞る）の `#[ignore = "backlog RED: ..."]` に書き戻し、`#[ignore = "backlog RED(<id>): ..."]` にする
  （backlog 3d5285d5、ユーザー裁定 2026-11-16）。書き換えるのは**作業ツリーのファイルだけ**で、
  stage も commit もしない（呼び出し側の index を巻き込まないため。コミットは呼び出し側が行う。
  コミットするまでは tree が dirty なので、clean tree を要求する `edit --repro-test` 等は拒否する）。
  数えるのはコード中の `#[ignore` 属性だけで、コメントや文字列・文字リテラル中の記述は数えない。
  repro にテスト名フィルタ（libtest と同じく fn 名への部分一致）があれば、対象はフィルタが選ぶ
  テストの `#[ignore]` **だけ**であり、選ばれるのはちょうど 1 つで、それが id の無い RED でなければ
  ならない（別 id 付き・RED でない・該当なし・複数該当はいずれも書き換えずに失敗）。照合するのは
  fn 名だけなので、`tests::red_a` のようなモジュールパス付きのフィルタは何も選ばず、書き換えずに
  失敗する。既知の残余: 該当ファイルが 1 つだけのときは `-p` をその `Cargo.toml` と照合しない
  （repro はその `-p` で実行済み）。`tests/` の外を指す `[[test]] path = ...` は見つからず失敗する。フィルタが無い
  repro は、id の無い RED 属性がファイルにちょうど 1 つのときだけ書き換える。対象が既に
  `RED(<id>)`（同じ id）なら変更しない。`pytest` / script の repro は `#[ignore]`
  の慣例が無いので書き戻さず、その旨を stderr に出す（exit は変わらない）。それ以外で書き戻せない
  場合 — `cargo test` の repro が `--test` を名指さない・複数名指す、該当ファイルが無い/複数で
  決められない、読めない/書けない、id の無い `#[ignore = "backlog RED`（旧来の `"RED`）が無い、上の選択が成立しない —
  は成功扱いにせず、`error:` を stderr に出して exit 1 で終わる。行は既に起票済みで取り消さない
  （再 `add` せず、手で `RED(<id>)` を書く）。他のファイルを推測で書き換えることはしない。
- 起票済みタスクの RED テストを `#[ignore]` へ移したら、保存済み repro を
  `backlog edit <id> --repro-test "cargo test -p <crate> --test <file> -- --ignored"` で更新する。
  コマンドは `add --repro-test` と全く同じく実行され（HEAD の一時 worktree）、同じ repro 記録が
  保存されるが、`reproduced` のときだけである。`not-reproduced` / `undetermined`（`-- --ignored`
  無しでテストが1件も実行されない場合を含む）は outcome を名指して非0終了し、store はバイト単位で
  変わらない。`pending` でないタスクは拒否される。同じ `edit` の他のフラグ（`--title`・`--tag` 等）は
  repro が受理されたときにだけ一緒に書き込まれる。
- テストを1件も実行しなかった exit 0 の実行は `not-reproduced` ではなく `undetermined`
  （拒否、`repro outcome undetermined`）。libtest の `test result:` 行（テストバイナリごとに1行）全体で
  `passed + failed` の合計が 0 の場合（`-- --ignored` 無しの `#[ignore]` テスト = `0 passed; 1 ignored`、
  何にも一致しないフィルタ = `filtered out`）と、`test result:` 行の無い `cargo test` の exit 0 がこれに当たる。
  libtest 形式でない pytest / スクリプトの出力は従来どおり exit code で判定する。

### 保留は無い — 実証されたら open、されなければ close

ユーザー裁定（2026-11-13）:「保留はありえない実証されないならclose,実証されたらopen」「起票しますか?というのはもう聞かないこと。実証されたら起票、そうでないなら破棄。それは自動で実行していくこと。それを仕組みとしていれて」。

- open 行は保存済み repro が**今も再現する間だけ** open である。`next --claim`（払い出す候補）と `recheck`（全 open 行）が再実行して判定する。
- 再実行の判定は 4 値（`evidence::RecheckVerdict`）:
  - **reproduced** — 振る舞いとしての失敗（cargo の `test result: FAILED`、pytest exit 1、script の exit 1 と 3..=125）。open のまま。
  - **not-reproduced** — exit 0 で 1 件以上のテストが走った。自動 cancel。
  - **not-demonstrated**（環境 unavailable / 起動すらできない）— script の exit 2（この repo の script 規約で「環境が無い」。例: `scripts/tests/blastguard-2287ebae-v9fs-target.sh` の `no v9fs dir`）・exit 126/127、exit 0 だがテストが 0 件（`0 passed; 0 failed`・何にも一致しないフィルタ・`test result:` 行の無い cargo）、pytest exit 4/5、保存済み cmd がパースできない／allowlist 外、script が HEAD で追跡されていない。自動 cancel。
  - **undeterminable**（インフラ要因）— timeout（cargo lock 待ちを含む）、シグナル終了（script の exit ≥128 または exit code 無し）、spawn 失敗、git 問い合わせ失敗、作業ツリーが dirty、不正な `BACKLOG_TEST_TIMEOUT_SECS`、build/compile 失敗（壊れた HEAD がチケットを一斉に close しないため）、`test result: FAILED` も build marker も無い cargo の非 0、pytest の exit 2/3 や build marker。**自動 cancel しない**: `next --claim` は拒否（非 0、行は触らない）、`recheck` は行を残して非 0 終了（CLAUDE.md §3）。
- 起票側も同じ境界: `add --repro-test` / `edit --repro-test` は reproduced の時だけ書く。script の exit 2 は（以前は RED 扱いだったが）not-demonstrated として拒否される（＝破棄）。
- テストが書けるなら必ず `--repro-test`、運用・設計・仕様の食い違いなどテストにできないものだけ `--untestable "<理由>"` で起票する（ユーザー裁定 p-6ceabdc7。2つは同時指定できない）。空・空白だけの理由は exit 2 で何も書かない。行は `pending` で理由を逐語で保存し、`list` に `[untestable]` と出る。`recheck` は cancel しないが、`next` / `next --claim` は払い出さない（2026-10-15 の裁定のまま）。`edit --repro-test` が受理されると untestable は外れる。

`add` はタイトルと project から求めた **content hashkey** (`title` を trim → Unicode NFKC → 小文字化 →
連続空白の1個への圧縮 → 前後の記号除去 したものと project を FNV-1a 64bit で畳み込んだ 16 桁 hex)
で内容の重複を検出する。次のいずれかに該当する場合、`add` はエラーで拒否される。`done` の重複はブロックしない:

- 同じ hashkey を持つ既存タスクが `pending` または `failed` である。repo store では store の repo が全行の
  identity なので、正規化後のタイトルが同じで label がこのマシン上の実在する別 repo でない行（別マシンの path 等）も
  同一扱いになる（別 repo かどうか判定できない場合も拒否）。
- `condukt` が（plugin cache を先に、次に PATH を探して）見つかり、`condukt state is-claimed --hashkey <h>` が exit 0 (= 他セッションの
  live なクレームが握っている) を返す。exit 1 は stdout に `"claimed": false` が付いている場合に限り
  「クレームなし」と読む。それ以外 — `condukt` が見つからない・起動失敗、0/1 以外の exit code (例: 3 = claim registry
  を読めない)、`claimed` フィールドを伴わない exit 0/1、exit 1 に `"claimed": true` (exit と
  claimed の不一致)、シグナル終了、時間内に答えが返らない — は
  クレーム確認ができなかったことを意味し、`add` は理由を添えて**拒否**される (live な claim 済みタスクの
  重複を排除できないため)。「判定不能」を「クレームなし」とは読まない。

いずれの拒否も `backlog add --force` で意図的にバイパスできる。

`backlog list --json` の各要素には `hashkey` フィールドが含まれる (title + project から計算、保存はされない)。

store は repo ごとに解決される (`<repo root>/.backlog/tasks.toml`)。

- **read は project フィルタを掛けない:** どの checkout が書いたものであっても、ファイル内の
  全タスクがスコープ内。

  - 本 repo の store で pending/failed をラベル別に数えると macOS 265、WSL 70、`C:/…` 5。

  再測定コマンドを実行すること。

  ```sh
  python3 -c "import collections,tomllib; d=tomllib.load(open('.backlog/tasks.toml','rb')); \
    print(collections.Counter(t['project'] for t in d['task'] if t['status'] in ('pending','failed')).most_common())"
  ```

  よって `--project` は「どの store のことを言っているか」の **assertion** になる — この repo を
  指すなら何も変わらず、別の repo を指すのは（絞り込み結果ではなく）エラー。`--all` は受理される。
- **repo root が上に無い cwd には store が無い:** `add` と `list` は理由を述べて拒否し、
  cross-project な `~/.backlog` へフォールバックしない。`next` も同様に拒否する。共有 store を明示的に使いたい場合は
  `~/.backlog/config.toml` で `store_dir` を pin する（pinned store は複数 project を持ちうるので、
  そこでは `--project` は従来どおりのフィルタ）。
- **GitHub issue ミラーの無効化 (`github_mirror`):** `~/.backlog/config.toml` に
  `github_mirror = false` と書くと、backlog は issue ミラーのために `gh` を一切呼ばない。
  `add` は行を通常どおり書く（primary branch への land も従来どおり）が issue を作らず、
  `done` / `cancel` / `recheck` の inline close もせず、`sync` は（dry run も含めて）何もしないで exit 0 する。
  いずれもミラーが無効である旨を 1 行出し、SessionStart hook は「GitHub mirror drift」の代わりに
  その 1 行を注入する。キーが無いか `true` なら従来どおりミラーする。bool 以外の値
  （例: `github_mirror = "no"`）は既定値に倒さずエラーとして報告し、ミラーしない
  （`add` / `sync` は非0で終了、`done` 等は issue を閉じずに `error:` を出して非0で終了する）。
  **`config.toml` が存在するのに読めない／TOML として不正な場合も同じ扱い（判定不能はミラーしない）:**
  既定値（ミラー ON）には倒さない。`add` / `sync` / `done` / `cancel` / `recheck` は `gh` を一切呼ばず、
  `config.toml` の名前を含む `error:` を出して非0で終了する。`add` / `sync` / `recheck` は副作用の前に拒否する
  （`recheck` は行を一切触らない）。`done` / `cancel` はローカルの状態変更を先に行うが、issue は閉じず非0で終了する。
  `config.toml` が存在しない場合だけ、従来どおり全項目が既定値（ミラー ON）になる。

`project` フィールド自体は残る（誰が起票したかを示し、そのラベルが推測だった場合は `list` が
`[project unresolved: …]` と表示する） が、**何が見えるかを決めるものではなくなった**。

store は兄弟関係の 2 ファイルからなる: `tasks.toml`（live キュー）と `tasks.done.toml`
（終端状態 — `done` / `cancelled` — の行すべて）。`.backlog/tasks.toml` の done ファイルは
`.backlog/tasks.done.toml`。

- **読み取りは和集合を見る:** reader は両ファイルの行を返す。
  `list --status done`・`done <id>`・`edit <id>` は、done ファイルにしか無い行も見る。
  `sync` も同様に見る。near-duplicate 走査は終端行を peer として出さない。重複ガードの判定は従来どおり（`done` 行はどちらのファイルに
  あっても再 add をブロックしない）。
- **終端が勝ち、終端は最終:** 同じ id が両ファイルにあるとき（例: git merge が完了済みタスクを
  `tasks.toml` に `pending` として戻した）、返るのは終端側の行 1 件で、`next` はそれを渡さない。
  `done`/`cancelled` のタスクへの `edit --status pending|failed` は非0終了で拒否され、`fail` も
  拒否される。タスクは終端のまま。既に done のタスクへの `done` は従来どおり冪等な成功。
- **壊れた done ファイルはエラーであり、空ではない:** `tasks.done.toml` が無いのは、まだ何も
  完了していないというだけ。存在するのに読めない/パースできない場合、`list` と `next` はそのファイル名を含むエラーで非0終了し、done 行を黙って欠いた一覧は出さない。`add`・`done`・`edit`・`fail`・`sync` も同様に非0終了し、done 行を上書きする書き込みは起こさない。SessionStart フックは空キューでは
  なく「store UNREADABLE」通知を注入する。
- **書き込みは振り分ける:** 保存のたびに終端行は done ファイルへ、それ以外は `tasks.toml` へ書く。新たに終端になった行は末尾に追記されるので、完了の git diff は純粋な追記に
  なる。done ファイルに既にある行は位置を保ち、内容が変わったとき（`sync` の記録や notes 編集）だけ
  その場で書き換える。done ファイルを先に書き、中身が変わらなければ書き直さない。`tasks.toml` はアトミックに置換
  される（fsync した一時ファイル + rename）。2 回の書き込みの間でクラッシュすると行が両ファイルに
  残るが、終端優先の和集合で解決される。
- **古いバイナリの行は次の書き込みで移行される:** `tasks.toml` に残った
  `done`/`cancelled` 行は通常どおり一覧に出て、いずれかのコマンドが store を保存した
  次の機会に done ファイルへ移る。

`.gitattributes` は `.backlog/tasks.toml` と `.backlog/tasks.done.toml` の両方に `merge=backlog` を指定する。
`backlog merge-driver <base> <ours> <theirs>`（git の
`%O %A %B`）が行単位ではなくタスク id 単位でマージする:

- id の和集合をとる。片側で（base に対して）削除され他方で未変更のタスクは削除のまま。片側だけで
  変更されたタスクはその側を採る。
- 同じ id が両側で異なって編集された場合は
  **conflict**: どちらも採らず非 0 終了する。edit/delete、同じ新 id が異なる内容で追加された場合も同様。`<ours>` は手を付けず、git がファイルを unmerged として
  人間に返す。
- パースできない入力は非 0 終了で `<ours>` は不変。
- 文字列 `id` を持たない行、1 入力内の id 重複、未知の
  top-level キーの場合も非 0 終了で `<ours>` は不変。
  clean な結果はアトミックに書かれる。

repo ごとに driver を設定するには次を実行すること。

```sh
backlog merge-driver --install   # repo 内で実行すること
```

これは実行中のバイナリを `<git common dir>/backlog/merge-driver` へコピーし（linked worktree
で共有され、`prune-plugin-cache.py` が削除する version 付き plugin cache の外にある）、repo の
`merge.backlog.driver` を `'<そのパス>' merge-driver %O %A %B` に設定する。コピーは install した
版のスナップショットなので、更新するには `--install` を再実行する。失敗はすべて非0終了になり、
driver キーはコピーが存在してからしか書かれない。

store は意図的に checkout に追従する (`<repo root>/.backlog/tasks.toml`、linked worktree は
それ自体が root)。

`next --claim` は、より **広い** ロックを先に取り、claim を store の場所ではなく project の
**identity** で鍵付けした machine-global な ledger に記録する:

- ロック順序 (逆順にしないこと): `~/.backlog/claims/<slug>.lock` (project 全体) → `<store>.lock` (この checkout)
- ledger: `~/.backlog/claims/<project-slug>.json`、linked worktree は main working tree に正規化されるので、同一
  プロジェクトの全 checkout が 1 つの ledger を共有する。`<project-slug>` は `backlog lock` と同じ
  FNV-1a の project ハッシュ。
- entry (**lease**) は holder の生存が 1h (`CLAIM_STALE_SECS`) 観測されないと除外をやめるので、
  死んだ claimant が全 checkout でタスクを永久にロックすることはない。記録自体は 7 日保持する。
- 「生存の観測」= claim 時刻と holder の最後の lease heartbeat のうち新しい方。`next --claim` は
  claim したセッション (`CLAUDE_CODE_SESSION_ID`) を記録し、`backlog driver heartbeat --session-id S
  --project P` は P の ledger 上の S の **まだ生きている** lease も更新する。したがって 1h 以内ごとに
  heartbeat する driver は、タスクに何時間かかっても claim を保つ (backlog 486e83ca)。期限切れの
  lease は蘇生しない。セッションの無い lease (旧バイナリの entry やセッション外の claim) は従来どおり
  claim 時刻だけで期限切れになる。lease を更新できない (例: ledger が読めない) 場合、heartbeat はその旨を出して非0終了する。heartbeat フィールドが壊れていれば
  ledger 全体がパース不能となり、holder を死んだとはみなさず claim を拒否する。

このパス上の判定不能はすべて **claim を拒否** し、理由を stderr に出して非0終了する。exit 0 +
`no pending tasks` (= driver は「仕事がない」と読む) には決して倒さない。対象は: ledger ロックを取れない / ledger が読めない・パースできない / tasks-file ロックを
保持できない / project identity を解決できない。拒否は空のキューではない。ledger ディレクトリを作れない場合と ledger が書けない場合も同様に拒否される。

#### lease はトラックされた store に書かない — `claimed` は導出値

claim（lease）が書くのは **ledger だけ** である。`next --claim` は lease のためにトラックされた `.backlog/tasks.toml` を
変更しない（唯一の例外は再現しなくなった候補の自動 cancel で、これは `cancel` と同じ store 書き込みであり linked worktree でだけ行われる。その store 変更は commit すること）。SessionStart の requeue も claim を
理由に行を書き換えない。したがって claim しても git worktree は汚れない。`claimed` は **導出**
ステータスで、行ごとに保存されたステータスと生きた lease (あれば) から決まる:

- 生きた lease を持つ `pending` 行は `claimed` と表示する。
- 生きた lease を持つ `failed` 行は、lease がその行の `updated_at` より **厳密に後** に取られた
  場合 (古い failed タスクの再 claim) だけ `claimed` と表示する。claim と同時かそれ以降に更新された
  行 (claimant が `fail` した) は `claimed` と表示せず、`--status failed` がそれを選ぶ。
- `done`/`cancelled` 行は決して `claimed` と表示しない。

この規則は表示だけのものである。`next` / `next --claim` からの除外は生きた lease だけで決まるので、
claimant が直前に fail したタスクは `claimed` と表示されないが、lease が期限切れになるまで配られない。

- `next --claim` は従来どおり `"status": "claimed"` でタスクを出力する。
- 素の `next` は lease 中のタスクを返さない。`list` (テキストと `--json`) は上記の導出ステータスを表示する。
  status フィルタは導出後に適用される: `--status claimed` は
  `claimed` と表示される行を選ぶ。`--status pending` は lease 中を含まない。
- 旧バイナリが `status = "claimed"` で保存した行は `pending` として読む。除外するのは生きた lease
  だけ。その行は、無関係なコマンドが次に store を保存したときに `pending` として書き直される。
- lease を解放するのは、保有セッションが実行する `backlog unclaim <ID>` だけである。`done`/`fail`/`cancel` は lease を解放しない。
  `edit --status pending` も lease を解放しない。終端でないタスクの lease は、holder の
  最後の生存観測から 1h で期限切れになるか、holder が `unclaim` するまで除外を続ける。
- `ask park --task <ID> --question-file <F>`（fde-multiplex）: 質問を `~/.backlog/asks/<project-slug>/` に先に記録してから claim を解放する（書込み失敗なら claim は保持）。`next --claim` は open な ask を持つタスクを除外/拒否し、answered なタスクを他の pending より先に返して ask に `consumed_at` を付け、ask store が読めなければ非0で終わる。
- `driver register` は、そのプロジェクトの live driver が `driver_slots`（`~/.backlog/config.toml` のトップレベル整数、既定 2）を満たしていると拒否される。live 数や上限が判定不能でも拒否。parallelguard の負荷上限は未接続（`src/driver/slots.rs` の TODO）。
- `unclaim <ID>` が書くのは ledger だけで、トラックされた store は書かない（そのため primary でも実行できる）。
  `CLAUDE_CODE_SESSION_ID` が lease の session と一致するとき、ID の生きた lease を取り除く。タスクは
  `pending` のままで、すぐに再び claim できる。生きた lease が無い・lease が他セッションのもの・lease に
  session id が無い（holder を判定できない）・呼び出し側に `CLAUDE_CODE_SESSION_ID` が無い・ledger を
  ロック/読み/書きできない場合は、ledger を変えずにどのケースかを示して非 0 で拒否する。
- `list`・素の `next`・`next --claim` は同じ方法 (上記の project identity) で ledger を特定する。
  repo 外ではその identity は正規化した cwd。identity を解決できない (例: worktree の `.git` リンクが
  切れている) か、ledger が存在するのに読めない・パースできない場合、`list` と素の `next` は
  **拒否** する (非0終了、理由は stderr、stdout は空)。claim 済みかもしれないタスクを pending と
  表示することはない。
- store 乖離チェックは lease 中のタスクを「キューに残る作業」に数えない。

git で追跡しているのは `bin/backlog` ランチャーだけである。ランチャーは配布先プラグインで隣に置かれたプラットフォーム別の `backlog-<os>-<arch>` バイナリを exec し、ホスト用のビルドが無ければ（空出力で exit 0 ではなく）非 0 で終了する。
