# parallelguard: 過負荷で止めるのは新しい subagent（Agent / Task）だけにする

## 背景（ユーザー、2026-12-22）

「parallelguardの問題で負荷が高くなると負荷対策のpromptすら通らなくなる。これについて対策したい。新規のsub agentは60%越えたら立てないとか、sub agentをqueueにする処理をいれるとか」

裁定（2026-12-22、AskUserQuestion、推奨を選択）:
- 止める対象: 「新規 subagent だけ」 — 過負荷で止めるのは Agent / Task の起動だけ。Bash・Read・TaskStop など他のツールは負荷に関係なく通す。
- subagent の扱い: 「順番待ちの queue」 — セッションをまたぐ FIFO の整理券。予算内だけ待ち、超えたら「queue の N 番目、再試行して」と拒否。負荷が下がったら先頭から順に通す。
- 閾値: 「PSI some avg10 ≥ 60」 — 今の指標のまま。MemAvailable < 1 GiB も過負荷に含める。

## 根拠（逐語、e3e2ca014 以降の main = bf5f9a1e1）

- crates/parallelguard/hooks/hooks.json: PreToolUse の `"matcher": ""` で `parallelguard gate` を全ツールに掛けている。
- crates/parallelguard/src/main.rs:18-20 「Overload means any PSI `some avg10` >= 60.0 or MemAvailable < 1 GiB. A load that cannot be measured is overload (fail closed). `gate` waits up to `PARALLELGUARD_WAIT_BUDGET_MS` (default 5000 ms, capped by the 10 s hook」
- crates/parallelguard/src/main.rs:460-470: 過負荷なら `tool_gate::wait_for_headroom` で待ち、下がらなければ `queue.enqueue` して「順番待ちの列に並びました（前に {pos} 人）。先頭から順に通します。再試行してください。」で Deny する（ツール名に関係なく）。
- crates/parallelguard/src/ledger.rs:208 `matches!(tool_name, "Task" | "Agent")`: subagent の台帳 slot は Agent / Task だけ。
- docs/GLOSSARY.md:78 「PreToolUse（全ツール）の `gate` が PSI some avg10 >= 60.0 または MemAvailable < 1 GiB（測れない場合も）を過負荷として最大 `PARALLELGUARD_WAIT_BUDGET_MS` 待ち、下がらなければ「再試行」付きで deny する。」

## 要件

### R1 main セッションの Agent / Task 以外のツールは負荷で止めない
main セッション（subagent の中ではない）から呼ばれた Agent / Task 以外のツール（Bash、Read、Grep、Edit、Write、TaskStop など）の PreToolUse は、PSI some avg10 が 60 以上・MemAvailable が 1 GiB 未満・負荷が測れない、のいずれでも待たず deny せず、順番待ちの列にも並べない。

### R2 Agent / Task は過負荷で順番待ちの queue に入る（今の挙動を Agent / Task に限って保つ）
Agent / Task の PreToolUse は、過負荷なら予算内だけ待ち、下がらなければ FIFO の列に並べて「前に N 人」を示して deny する。順番は過負荷のあいだだけ守る（今の実装 main.rs:472「Load is fine: pass regardless of queue position (the FIFO orders sessions only while overloaded)」をそのまま保つ。平常負荷では列の位置に関係なく通す）。負荷が測れないときは過負荷（fail closed）。台帳 slot の上限も従来どおり。

### R4 実行中の subagent は過負荷のあいだ止める（pause）
追加の要望（ユーザー、2026-12-22、逐語）: 「処理中のsub agentもpauseするかqueueにするかも処理してほしい」「処理が重くなると、すべてがslow downし、処理全体がすすまなくなる」。
subagent の中から呼ばれたツール（payload に `agent_id` がある。判定は既存の `harness_core::hook::payload_is_subagent`、crates/harness-core/src/hook.rs:316 「measured discriminator is the payload: Claude Code adds `agent_id`」）は、ツールの種類に関係なく、過負荷なら予算内だけ待ち、下がらなければ「過負荷のため一時停止中。再試行して」と deny する。main セッションの Agent / Task 以外のツールは R1 のとおり止めない。
main か subagent かが判定できない payload は subagent とみなす（制限側）。

### R3 文書を実挙動に合わせる
docs/GLOSSARY.md の parallelguard 行、crates/parallelguard/src/main.rs 冒頭の doc comment、crates/parallelguard/README（あれば）を、過負荷で止めるのは Agent / Task だけ、と同じコミットで直す。
