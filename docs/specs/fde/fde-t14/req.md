# fde: 待っているだけの親セッションを止める過剰判定 3 件 (ANALYSIS-goal-gap-20261214 §7 候補 T14)

target は harness の crates/fde（Rust）。subagent の作業を待つだけの親セッションが、fde 自身に止められる。

要件:
- R1: `fde stop-gate` は、subagent（Agent ツール経由のプロセス）が登録した target を親セッションの stop の block 理由にしない。
  subagent が登録した target は systemMessage（advisory。block しない）に落とし、target の root と未完了の旨を逐語で載せる。
  帰属が判定不能（owner.json が読めない・壊れている等）の場合は今どおり block する（CLAUDE.md §3）。
  親セッション自身が登録した未完了 target は今どおり block する。
  実現方法（判別シグナルは環境変数ではない。CLAUDE_CODE_CHILD_SESSION は親にも存在し判別不能と、specforge draft が blastguard interactive.rs:38 を根拠に指摘した）:
  fde に SubagentStart / SubagentStop の hook（`fde subagent-start` / `fde subagent-stop`）を足し、payload の session_id と agent_id で、
  その session の実行中 subagent の集合を state dir に記録する（start で追加、stop で削除、1 件の TTL は 2 時間）。
  stop-gate は、owner が自 session の未完了 target があり、かつ「この session に実行中の subagent が 1 件以上あると確実に読めた」ときだけ
  block せず systemMessage に落とす。集合が読めない・壊れている・agent_id が無い payload を記録した形跡がある、のいずれかなら判定不能で今どおり block。
  実行中 subagent が 0 件なら今どおり block。
- R2: fde gate は、引用符付き heredoc（<<'EOF' / <<"EOF" / <<-'EOF'）の本文を Bash の語の解決（state dir・target の判定）から外す。
  本文にある backtick や $ や target のパス文字列は、書き込み系コマンドの引数の語として deny の理由にならない。
  `<<-` は終端行の先頭タブを無視して終端を判定する。終端行が無ければ本文は最後まで（シェルと同じ）。
  引用符無し heredoc（<<EOF）は今どおり（本文はシェルが展開するので従来の判定）。heredoc の外の語は今までと同じ判定。
  引用符付き heredoc の本文を外しても、同じコマンド行にある heredoc 外の書き込み先（例: `cat > <未批准 target 内のパス> <<'EOF'`）は deny のまま。
- R3: 待機用の読み取り形を新設する: `fde wait [TARGET] [--timeout SECS]`。target が批准済み（`fde status` が 0 になる）になるまで、
  または timeout まで、状態を読むだけでポーリングする。exit 0 = 到達、1 = timeout、2 = 判定不能（target 未登録・状態読み取り不能など。黙って 0/1 にしない）。
  何も書かない。fde gate は、この `fde wait [TARGET] [--timeout SECS]` の単独呼び出しを未批准 target でも常に allow する
  （連結・リダイレクト・他のコマンドとの合成は従来の判定）。

仮定: subagent は親と同じ session id を共有する（stop-gate が subagent の登録を親の所有として数えた、という ANALYSIS §7 の観測が根拠。実測は未）。
SubagentStart / SubagentStop の payload は session_id と agent_id を持つ（未検証。持たなければ R1 は block のまま＝今と同じで、悪化しない）。
`fde wait` の timeout 既定は 600 秒、ポーリング間隔は 2 秒。
課題の種類は harness。
