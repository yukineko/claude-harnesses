# wants-order — loop の処理順を p0/p1 → wants-list → p2 → charter にする（want b947c94d）

出所: 2026-12-23 ユーザー裁定（逐語）「wants-listにないときはp2にすすみ、それもないならcharterを実施し、wants-listに作業リストを定め、loopはwants-listからタスクを実行する」。
charter goal: .compass/charter.md next_action（作業リストは wants-list に置く、順序の裁定）。

## 現状（逐語）

- `crates/backlog/src/wants.rs:729` `.filter(|w| w.status == STATUS_READY)` — `next --claim` の昇格（promote_for_claim）が見るのは ready の want だけ。captured / specified の want があっても p2 issue が claim される。
- `crates/fde/skills/loop/SKILL.md:189` 「issue キューに claim できるものが無く、`backlog want list --project "$PWD"` に captured / specified の want があるときは、最古の 1 件を次の順で進める」 — captured / specified の want の消化は p2 を含む issue キューが空になった後。
- `crates/fde/skills/loop/SKILL.md:231` `compass enqueue --opportunity <id> --repro-test "<RED を再現するコマンド>"` — 補充（3-1b）は charter から backlog issue を 1 件積む。wants-list に作業リストを定めない。
- `docs/specs/wants-list.md:98-100` 「2. `ready` の want」「3. p1 / p2 の issue。」「4. キューが空なら既存どおり compass 補充（3-1b）、その後 `captured`/`specified` の want の spec 化・RED 作成」 — 仕様書の順序も captured / specified の want を p2 の後に置く。

## R1 — `backlog next --claim` は p2 より先に未 ready の want を示す

`--id` も `--tag` も無い `backlog next --claim` で、claim できる p0/p1 issue が無く、昇格できる ready の want も無く、範囲内に captured または specified の want が 1 件以上あるとき、p2 issue を claim しない。何も claim せず、stdout に JSON `{"want_to_advance": {"id": "<want id>", "status": "<captured|specified>"}}` を 1 行出して exit 0 で終わる（選ぶ want は優先度 p0→p2、同順位は captured_at 昇順の先頭）。
対照: p1 issue があればそれを claim する。want が無ければ p2 issue を従来どおり claim する。ready の want があれば従来どおり昇格して claim する。

## R2 — loop SKILL の 3-1 / 3-1a が新しい順序を書く

`crates/fde/skills/loop/SKILL.md` の 3-1 は取り出し順を p0 → p1 → wants-list（ready は昇格して claim、captured / specified は `want_to_advance` を返す）→ p2 → 補充 と書き、`want_to_advance` を受けたら 3-1a でその want を進めると書く。3-1a の着手条件から「issue キューに claim できるものが無く」を外す。

## R3 — 補充（3-1b）は wants-list に作業リストを定める

3-1b は、charter から起こした作業を `backlog want add` で wants-list に積む手順にする。`compass enqueue` で backlog issue を積む手順は 3-1b から外す。

## R5 — wants-list に処理できる want が残っている間は停止を block する（P-wants）

出所: 2026-12-23 ユーザー指示（逐語）「memoryとかの問題で止まったのなら、そもそもそれはhookするべき、仕組みがないなら、その仕組みを実装してほしい」「判断するな」。
観測: 2026-12-23、wants-list に p1 の want が積まれたまま、モデルが「次は b947c94d から着手します」と報告してターンを終えた。どの Stop hook も block しなかった。P-driver は driver 登録のある session だけが対象（`crates/fde/src/p_driver/mod.rs:6-10` 「A session that is a live /flow driver (a registration for this session in the backlog driver registry ...) must not stop while work remains」）。

`fde stop-gate` に P-wants を加える。Stop payload の cwd が属する git repo の `.backlog/wants.toml` に、status が captured / specified / ready の want が 1 件以上あれば、driver 登録の有無・`stop_hook_active` の値に関係なく block し、理由に残っている want の id・status・title を並べる。回数で allow に落とさない（モデルの判断で止まれないようにする）。
抜け方は記録が残る明示の操作だけ: want を done / dropped にする（`backlog want done|drop`）。人間の判断が要る want は `fde pending add` に積んでから drop する。
wants.toml が無い repo は block しない（空のリスト）。wants.toml が読めない・壊れている・cwd が判定できないときは block し、理由に判定不能と書く（CLAUDE.md §3）。

## R4 — wants-list 仕様書の順序を合わせる

`docs/specs/wants-list.md` §3 の順序を p0/p1 issue → want（ready・captured・specified）→ p2 issue → 補充（charter から wants-list へ）に直す。
