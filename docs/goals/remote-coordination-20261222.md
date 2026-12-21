User goal 2026-12-22 (verbatim):
- 「fdeを並列で走らせないにしてもqueueを貯めることはできるか?」
- 「あと外部にmcpサーバを設置し、他のserverでの作業とかを同期したり連携したり許諾したりすることは可能だろうか」
- 「gateは止まってもいい、Askは処理したい、なにより止まらないことが大事。」
- 「操作する人間は一人であることを前提にする、認証は個人とし、個人の範囲で複数のマシンで処理をすすめられるようにしたい、それはpunlic ipごしでもやりたい」

Reading (to confirm with the user before design is fixed):
- One human operator; personal authentication; several machines of that person cooperate, also across public IP.
- Gates may block (block stays local, CLAUDE.md section 7); what must not happen is the WORK stopping: an Ask raised on machine A must be answerable from wherever the human is, and other machines keep draining their queues meanwhile.
- So the remote piece carries Asks (questions out, answers in), queue/status sync and notifications; the allow/block decision stays in each machine's local gate, which accepts a remote answer only after verifying it locally (e.g. a signature by the person's key), never by trusting the remote server.
Open questions for the user: transport/hosting (own VPS vs managed), key management (one personal key on all machines vs per-machine keys under one identity), which Ask classes may be answered remotely (all, or not delete/production/payment/external-send).

User answers 2026-12-22 (AskUserQuestion):
- relay: 「自分の VPS (推奨)」 (own VPS; removable by the user, section 7).
- keys: 「マシンごとの鍵を 1 人に束ねる (推奨)」 (per-machine keys bound to one personal identity; revoke one machine alone).
- remote Asks: 「すべて (推奨)」 (every Ask class may be answered remotely after local signature verification).

Further user goal 2026-12-22 (verbatim): 「問題管理とやりたいことゴールの管理はわけたいし、それも実行タスクにのるようにしたい」
Reading: issues (backlog: a task needs a failing --repro-test) and wants/goals are separate stores; goals must also reach the executor queue. Observed today: `backlog add` refuses a goal ("REFUSED, nothing written (no --repro-test was given)"), so this goal had to be filed as this doc. Candidate: compass (goal store, docs/GLOSSARY.md: "condukt 上流のゴール再接地＋次の一手導出") as the goal side, with its chosen step entering the same /fde:loop execution queue; to be designed.
