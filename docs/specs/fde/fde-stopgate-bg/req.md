# fde stop-gate: background 作業中は P-branch も通知だけにする

target: /home/hiroyuki_nakayama/src/.harness-worktrees/session-562eca5f （crate crates/fde）

## 観測（2026-12-22, session 562eca5f）
実装 agent を background で待っている間、Stop のたびに次が返り、モデルが 31 回呼び戻された
（`fde report` の "advisory stops while background tasks ran: 31"）:
"Stop hook blocking error from command: ... fde stop-gate: advisory only: 1 background task(s) are still running, so this stop is allowed although an owned target is not done (未完了). ... fde stop-gate: this session owns branch session-562eca5f ..., which has commits not merged into main. The goal is not reached: merge it ..."
文面は "advisory only ... this stop is allowed" なのに、実際の出力は `{"decision":"block"}` だった。

## 原因（コードの逐語）
- crates/fde/src/stop_gate.rs:280 `if !blocks.is_empty() && undetermined.is_empty() && background > 0 {` — advisory は P-report（未完了 target）にだけ適用される。
- crates/fde/src/p_branch.rs:166-171 `Ok(false) => Outcome::Block(format!("fde stop-gate: this session owns branch {branch} (worktree {}), which has commits not merged into main. The goal is not reached: merge it ...` — `evaluate(session, user_stop, stop_hook_active)` は background を受け取らない。
- crates/fde/src/stop_gate.rs:541-548 — P-branch は advisory と独立に毎回評価され、`combine_condukt_with` が `Outcome::Notice(n) => format!("{n}\n{c}")` で advisory の Notice を Block に包む。
- crates/fde/src/stop_gate.rs:72-100 `append_advisory` は P-report の advisory 成立時点で ledger に書くので、後で P-branch / P-driver が block に変えた stop も件数に入る。

## ユーザー裁定（2026-12-22, AskUserQuestion）
質問「P-branch も、background の作業が動いている間は通知だけに落としてよいですか？」への回答（逐語）:
「動いている間は通知だけ (Recommended)」— 選択肢の説明（逐語）: 「background が 1 件以上なら P-branch も systemMessage の通知にする。作業が終われば従来どおり block。判定不能は今までどおり block」
これは docs/rulings.md:707 "The P-branch block (own unmerged committed branch) is unchanged: it applies to every session and is bounded (merge clears it)." を、background 作業中に限って改める。
P-driver（/fde:loop の backlog 残作業）は対象外（選択肢「P-driver も含めて通知だけ」は選ばれなかった）。

## 要件
R1. Stop payload の `background_tasks` が 1 件以上の配列のとき、session が所有する branch に main へ未 merge の commit があっても、stop-gate は block しない。出力は `{"systemMessage": ...}` だけ（`decision` キーなし）、exit 0。systemMessage は branch 名を含み、まだ merge が要る（通知は完了ではない）ことを書く。
R2. `background_tasks` が空配列・キーなし・配列以外（文字列・数値・null・object）のときの P-branch は従来どおり block する（回帰ガード）。所有関係が判定不能なときも、background の有無にかかわらず従来どおり（初回 block、stop_hook_active の再入時は有界の allow）。user stop の AllowSilent も従来どおり。
R3. P-driver の block は background があっても block のまま（回帰ガード。既存 p_driver_block_beats_advisory と同じ）。P-report と P-branch がどちらも advisory になる場合、出力は 1 つの systemMessage（decision なし）で、両方の文面を含む。
R4. `stop-advisory.jsonl` に行を追記するのは、その stop の最終出力が block でないとき（advisory として stop が許された）だけ。最終出力が block の stop では追記しない。ledger に追記できなかった場合は従来どおり block。
R5. 文書を同じ commit で実挙動に合わせる: crates/fde/README.ja.md:81 付近（P-branch も background 中は advisory、P-driver は優先のまま）、crates/fde/skills/fde/references/a-understand.md の stop-gate advisory と「ゴールまで止まらない仕組み」の節、crates/fde/skills/loop/SKILL.md:301 付近、docs/rulings.md:707 の P-branch 記述に 2026-12-22 の裁定を追記（元の記述を消さず、改めた旨を残す）。fde の version を 3 ファイル lockstep で micro 以上上げる。
