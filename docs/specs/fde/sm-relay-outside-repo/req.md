# session-master: repo の外の cwd でも、自セッションの subagent 宛て SendMessage は通す

target: /home/hiroyuki_nakayama/src/.harness-worktrees/session-562eca5f （crate crates/session-master、文書は crates/fde も）

## 観測（2026-12-22, session 562eca5f）
fde の手順どおり未批准 target から `cd /tmp` で抜けたあと、自分が起動した検証 subagent 宛ての SendMessage が session-master gate に Deny された。cwd を git repo（main tree）に戻すと同じ SendMessage は通った。

## 原因（コードの逐語）
- crates/session-master/hooks/hooks.json:19 PreToolUse matcher `"Bash|SendMessage"`。
- crates/session-master/src/gate.rs:236-244 `state::with_state(c, ...)` が Err のとき `"session-master gate: 役割を判定できない（判定不能: {e}）ので SendMessage を Deny"`。`{e}` は crates/session-master/src/group.rs:68-69 `"{} から上に git repo が見つからない"`。この Err は relay::decide より前なので、宛先が自分の subagent でも Deny になる。
- crates/session-master/src/relay.rs:1-3 SendMessage を gate する目的は "cross-session relays go to the master only; member↔member is denied"。
- crates/session-master/src/relay.rs:95-107 repo 内の member は、宛先が登録済みセッションでなければ transcript_knows(transcript_path, to) で自セッションの subagent か確かめ、確かめられれば Allow。transcript_knows（relay.rs:120 以降）は JSON の構造（`agentId` / `agent_id` の完全一致、または Agent / Task の tool_use の `input.name` の完全一致）で照合する。
- crates/fde/skills/fde/SKILL.md:230 「未批准 target から抜ける: … `cd <絶対パス>` の単独呼び出し … は … 通る(例 `cd /tmp`)」。

## 方針（モデルの判断。可逆な内部設計）
repo の外では group（どの repo の誰が master か・登録済みセッション名）が分からないので、他セッション宛ての relay は判定できない（判定不能＝Deny のまま）。一方、宛先がこのセッション自身の subagent であることは transcript だけで確かめられ、group に依存しない。そこで:

## 要件
R1. SendMessage の payload の cwd が git repo の外（group が解決できない）でも、`to` がこのセッション自身の subagent だと transcript_path の transcript で構造的に確かめられる（relay.rs の transcript_knows と同じ照合: `agentId`/`agent_id` の完全一致、または Agent / Task の tool_use の `input.name` の完全一致）なら Allow する。`to` が `main`（大文字小文字・前後空白は relay.rs の normalize_to と同じ扱い）のときも Allow する。
R2. 回帰ガード（kind = guard）: repo の外で、`to` が transcript で確かめられない（該当なし・transcript_path なし・transcript が読めない・本文に文字列として出るだけで構造的な一致がない）なら、従来どおり Deny し、reason に「判定不能」と group が解決できなかった原因を含める。payload に session_id / cwd / to が無いときの Deny も従来どおり。repo 内の判定（master は Allow、member 同士は Deny、未登録は登録してから判定）は変えない。repo の外の Bash の扱い（push は Deny、master 専用でない Bash は Allow）も変えない。
R3. 文書を同じ commit で実挙動に合わせる: crates/session-master/README.ja.md の判定不能表（repo が見つからない行・SendMessage の行）と SendMessage の規則の節、crates/session-master/skills/session-master/SKILL.md の判定不能の説明、crates/session-master/src/gate.rs と relay.rs の module doc に、repo の外でも自セッションの subagent 宛てと `main` 宛ては通る旨を書く。crates/fde/skills/fde/SKILL.md:230 と crates/fde/README.ja.md:433 付近の `cd /tmp` の案内に、repo の外では他セッション宛ての SendMessage が session-master に Deny される（自分の subagent 宛ては通る）旨を書く。session-master と fde の version をそれぞれ 3 ファイル lockstep で micro 以上上げる。
