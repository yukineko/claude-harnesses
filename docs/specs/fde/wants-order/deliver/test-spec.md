# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: `session-6cb31756`
- 仕様 ID: `wants-order`
- 仕様 fingerprint (sha256 の全 64 桁): `1f4296e8e29163437a6ccc839318a7844df976cc126fa6c616df93a29ff3c2a1`
- 仕様の証跡 ID: SPEC-1f4296e8e291

## 3. 試験項目

### R1

- 要件文 (SPEC-1f4296e8e291-R1): `` `--id` も `--tag` も無い `backlog next --claim` は、claim できる p0/p1 issue も昇格できる ready の want も無く、範囲内に captured か specified の want があるとき、p2 issue を claim せず、その want を `want_to_advance` として示す。`--claim` の無い `backlog next` の出力は変えない。 ``
- 受入基準:
  1. ``captured の want 1 件と p2 issue 1 件だけの状態で `backlog next --claim` を実行すると、stdout は JSON 1 行 {"want_to_advance": {"id": "<そのid>", "status": "captured"}} で exit 0 になり、tasks.toml と wants.toml は変わらず、claim ledger に lease が増えない`` (SPEC-1f4296e8e291-R1-A1)
  2. `specified の want でも同じで、status は "specified" になる` (SPEC-1f4296e8e291-R1-A2)
  3. `claim できる issue が 1 件も無い場合も、captured の want があれば want_to_advance を返す` (SPEC-1f4296e8e291-R1-A3)
  4. `対象の want が複数あるときは優先度 p0→p2、同順位は captured_at 昇順の先頭を返す（古い p2 の want と新しい p0 の want では p0）` (SPEC-1f4296e8e291-R1-A4)
  5. `claim できる p0 または p1 の issue があれば、従来どおりそれを claim し、want_to_advance を出さない` (SPEC-1f4296e8e291-R1-A5)
  6. `範囲内に ready の want があれば、より高い優先度の captured の want があっても、ready の want を昇格して claim する` (SPEC-1f4296e8e291-R1-A6)
  7. `captured / specified / ready の want が無ければ（queued / done / dropped のみ）、p2 issue を従来どおり claim する` (SPEC-1f4296e8e291-R1-A7)
  8. `project が別 project を指す want は対象にせず、project が空の want は対象にする` (SPEC-1f4296e8e291-R1-A8)
  9. `wants.toml が読めないか parse できないときは非 0 で終了し、何も claim せず、want_to_advance も出さない` (SPEC-1f4296e8e291-R1-A9)
  10. `` `--tag` または `--id` を付けた呼び出しは want_to_advance を出さない `` (SPEC-1f4296e8e291-R1-A10)
  11. `` `--claim` の無い `backlog next` は、captured / specified の want があっても従来どおり p2 task の JSON か `no pending tasks` を出し、want_to_advance を出さない `` (SPEC-1f4296e8e291-R1-A11)
  12. ``既存の `cargo test -p backlog` と `cargo test -p fde`（P-driver の probes と `want promote` のテストを含む）が green のまま`` (SPEC-1f4296e8e291-R1-A12)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p backlog --test want_to_advance_r1_20261223` (失敗確認 EV-1 / 合格確認 EV-6)

### R2

- 要件文 (SPEC-1f4296e8e291-R2): ``loop SKILL の 3-1 / 3-1a は、取り出し順を p0 → p1 → wants-list → p2 → 補充 と書き、`want_to_advance` を受けたら 3-1a でその want を進めると書く。``
- 受入基準:
  1. ``crates/fde/skills/loop/SKILL.md の `### 3-1.` 節（見出しから次の `### ` まで）に文字列 `want_to_advance` と `3-1a` の両方がある`` (SPEC-1f4296e8e291-R2-A1)
  2. `` `### 3-1a.` 節に文字列 `want_to_advance` があり、旧条件の文字列 `issue キューに claim できるものが無く` が無い `` (SPEC-1f4296e8e291-R2-A2)
  3. `` `### 3-1a.` 節に `fde pending add` と `backlog want drop` の両方がある（人間の判断が要る want は pending に積んで drop する） `` (SPEC-1f4296e8e291-R2-A3)
  4. `` `### 3-1a.` 節に `fde pending resolve` と `backlog want add` の両方がある（回答が付いた want を wants-list に積み直す） `` (SPEC-1f4296e8e291-R2-A4)
  5. ``crates/fde/skills/loop/SKILL.md 全体に旧順序の文字列 `p0 → p1 → ready の want → p2` が無く、`p0 → p1 → wants-list → p2` がある`` (SPEC-1f4296e8e291-R2-A5)
  6. ``停止の出口を書く節（文字列 `止めてよいのは次の出口だけ` を含む節）に文字列 `P-wants` がある`` (SPEC-1f4296e8e291-R2-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test wants_order_r2_loop_skill_20261223` (失敗確認 EV-2 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-1f4296e8e291-R3): ``loop SKILL の 3-1b（補充）は、charter から起こした作業を `backlog want add` で wants-list に積む。`compass enqueue` で backlog issue を積む手順は 3-1b から外す。``
- 受入基準:
  1. ``crates/fde/skills/loop/SKILL.md の 3-1b 節（見出し `### 3-1b.` から次の `### ` まで）に `backlog want add` があり、`compass enqueue` が無い`` (SPEC-1f4296e8e291-R3-A1)
  2. ``同じ節に、charter が not-clear または判定不能なら want を積まずに報告して Step 4 へ進む、という記述（文字列 `not-clear`）が残る`` (SPEC-1f4296e8e291-R3-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test wants_order_r3_refill_20261223` (失敗確認 EV-3 / 合格確認 EV-9)

### R4

- 要件文 (SPEC-1f4296e8e291-R4): `順序を書いている文書（docs/specs/wants-list.md と backlog の SKILL.md・README）を新しい順序に合わせる。`
- 受入基準:
  1. ``docs/specs/wants-list.md に文字列 `p0/p1 issue → want（ready・captured・specified）→ p2 issue → 補充（charter から wants-list へ）` がある`` (SPEC-1f4296e8e291-R4-A1)
  2. ``docs/specs/wants-list.md に旧文字列 `4. キューが空なら既存どおり compass 補充` と `3. p1 / p2 の issue。` が無い`` (SPEC-1f4296e8e291-R4-A2)
  3. ``docs/specs/wants-list.md に文字列 `want_to_advance` がある。旧順序 `**p0 issue → p1 issue → `ready` の want → p2 issue**` を記録として残す場合は、同じ段落に文字列 `2026-12-23 に改訂` がある`` (SPEC-1f4296e8e291-R4-A3)
  4. ``crates/backlog/skills/backlog/SKILL.md・crates/backlog/README.md・crates/backlog/README.ja.md のいずれにも旧順序の文字列 `p0 → p1 → ready の want → p2` が無い`` (SPEC-1f4296e8e291-R4-A4)
  5. ``crates/backlog/skills/backlog/SKILL.md に文字列 `want_to_advance` がある`` (SPEC-1f4296e8e291-R4-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test wants_order_r4_docs_20261223` (失敗確認 EV-4 / 合格確認 EV-7)

### R5

- 要件文 (SPEC-1f4296e8e291-R5): `` `fde stop-gate` に P-wants を加える。Stop payload の cwd が属する git repo（linked worktree ならその worktree root）の `.backlog/wants.toml` に status が captured / specified / ready の want が 1 件以上ある間は、driver 登録の有無に関係なく、すべてのセッションの停止を block し、理由に残っている want の id・status・title を並べる。回数で allow に落とさない。出口は (a) want を done / dropped にする、(b) transcript にユーザーの明示的な停止指示がある（可視の allow、systemMessage で残りの want を列挙）、(c) `condukt circuit check --run flow-<session> --session <session> --no-compaction-axis` が、exit code と verdict が一致する trip で reason が `failure_streak`・`budget_over_cap`・`stall` のいずれか（測定済みの reason の許可リスト）を返す（可視の allow）、(d) 判定不能（payload・cwd・git の失敗、wants.toml が読めない・parse できない・status が欠落または未知、circuit check の subprocess の失敗・出力の parse 不能・exit code と verdict の不一致・許可リスト外の reason の trip）は既存の Undetermined と同じく初回 block・`stop_hook_active` の再入は可視の allow、だけ。Stop payload の background_tasks が 1 件以上でも block のまま（P-driver と同じ）。block の理由には抜け方（`backlog want done`・`backlog want drop`・`fde pending add`）を書く。 ``
- 受入基準:
  1. ``captured の want 1 件を持つ repo を cwd にした Stop payload（driver 登録なし、stop_hook_active=false、background_tasks なし）で `fde stop-gate` が decision block を返し、理由にその want の id と title が入る`` (SPEC-1f4296e8e291-R5-A1)
  2. `同じ状態で stop_hook_active=true でも block を返す` (SPEC-1f4296e8e291-R5-A2)
  3. `specified・ready の want でも block、queued・done・dropped のみなら P-wants は block しない` (SPEC-1f4296e8e291-R5-A3)
  4. `.backlog/wants.toml が無い repo では P-wants は block しない` (SPEC-1f4296e8e291-R5-A4)
  5. `cwd が git repo でないと確認できたときは P-wants は block しない` (SPEC-1f4296e8e291-R5-A5)
  6. `linked worktree の下位ディレクトリを cwd にしたとき、その worktree root の .backlog/wants.toml を読む（primary 作業ツリーの wants.toml ではない）` (SPEC-1f4296e8e291-R5-A6)
  7. ``transcript の最後のユーザー発話が既存の明示停止の判定（`user_stop`）に当たるとき、block せず systemMessage に残りの want の id を並べる`` (SPEC-1f4296e8e291-R5-A7)
  8. `` `condukt circuit check` が測定済みの trip（例: reason が streak 上限）を返すとき（driver 登録が無い session でも）block せず systemMessage を出す `` (SPEC-1f4296e8e291-R5-A8)
  9. ``circuit check が reason `idle_unmeasured` の trip を返すとき、stop_hook_active=false で block する`` (SPEC-1f4296e8e291-R5-A9)
  10. ``circuit check が reason `session_compacted` または許可リストに無い未知の reason の trip を返すとき、stop_hook_active=false で block する`` (SPEC-1f4296e8e291-R5-A10)
  11. ``P-wants が呼ぶ circuit check の引数に `--no-compaction-axis` が含まれる`` (SPEC-1f4296e8e291-R5-A11)
  12. `circuit check が exit 0 で verdict trip（または非 0 で verdict continue）を返すとき、reason が許可リスト内でも stop_hook_active=false で block し、理由に判定不能と書く` (SPEC-1f4296e8e291-R5-A12)
  13. `payload が parse できない・cwd が無い・git が失敗する・wants.toml が parse できない・status が欠落または未知のとき、stop_hook_active=false で block（理由に判定不能）、stop_hook_active=true で systemMessage 付きの allow` (SPEC-1f4296e8e291-R5-A13)
  14. `background_tasks が 1 件以上でも、captured の want が残っていれば block する` (SPEC-1f4296e8e291-R5-A14)
  15. ``block の理由に文字列 `backlog want done`・`backlog want drop`・`fde pending add` が入る`` (SPEC-1f4296e8e291-R5-A15)
  16. ``既存の `cargo test -p fde` の stop-gate テストが green のまま`` (SPEC-1f4296e8e291-R5-A16)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test p_wants_r5_20261223` (失敗確認 EV-5 / 合格確認 EV-10)
