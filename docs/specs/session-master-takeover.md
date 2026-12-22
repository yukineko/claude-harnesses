# session-master takeover — 届かない master から役割を引き継ぐ

## 背景（2026-12-22 の実測）

master はバックグラウンドセッション（`claude bg-pty-host ... --session-id 78af648a...`）で、
プロセスは生きているが idle で、ユーザーの画面から開けなかった。member（aa177700）は
`next` / push / rollout を Deny され、SendMessage も master の名前が未登録のため Deny された。
選出（`elect`）は「プロセスの生死が優先」なので、生きている master は TTL を過ぎても降格しない。
結局、人間の許可を得て master のプロセスを kill するしかなかった。

ユーザーの要望（逐語）: 「これをやれる仕組みをいれてほしい」。

## 要件

- **R1 takeover コマンド**: `session-master takeover --reason <TEXT> [--session ID] [--cwd DIR]`。
  呼び出したセッション（以下 me）が member で、現在の master が me 以外のとき、
  state の `master` を me にし、`promoted_at` を now にする。
  me が未登録なら登録（touch）してから行う。master が居ない（`null`）・死んでいる・期限切れの場合も
  選出（elect）を先に走らせず R1 を適用する（`previous` は旧 master id、居なければ `null`、`taken_over: true`）。stdout に JSON
  `{"master": <me>, "previous": <旧 master id または null>, "taken_over": true}`、exit 0。
- **R2 記録**: 成功した takeover は state の `takeovers` 配列に
  `{"from": <旧 master>, "to": <me>, "at": <now>, "reason": <TEXT>}` を追記する。
  `session-master status` の JSON は `takeovers` を含む（直近 20 件まで保持。古いものから捨てる）。
- **R3 拒否（master・`takeovers`・通知は変えない。呼び出し元の登録・heartbeat は他の全コマンドと同じく保存される〈2026-12-22 判断: 測れない害が無いので仕様を実装に合わせた〉・exit 1・stderr に理由）**:
  - (a) `--reason` が無い、または空白だけ。
  - (b) queue に `in_progress` の item がある（旧 master が実行中かもしれず、二重実行を防げない）。
    理由文に item id を含める。
  - (c) `drain.lock` が他プロセスに保持されている（background push の実行中）。
- **R4 判定不能は拒否**: state を読めない・lock を取れない等は exit 2（変更しない）。
- **R5 既に master**: me が既に master なら何も変えず exit 0、
  `{"master": <me>, "previous": <me>, "taken_over": false}`。`takeovers` に追記しない。
- **R6 降格の通知**: 旧 master の次の UserPromptSubmit（`hook prompt`）の additionalContext に、
  降格したことに加えて takeover した session id と reason を出す
  （例: 「master → member に降格した（takeover by <me>: <reason>）」）。
- **R7 再選出で戻らない**: takeover 後、旧 master が生きていて heartbeat / touch / role / status を
  呼んでも、master は me のまま（旧 master は member と判定される）。
- **R8 gate**: member が自分の session で `session-master takeover --reason ...` を Bash で実行するのは
  gate で Allow（Deny されない）。他セッションの `--session` を付けたものは従来どおり Control として Deny。
  **R8 は回帰ガード**: 現行 gate が既にこの挙動なので PASS で完了とする（RED→GREEN は要求しない）。
- **R9 文書**: `crates/session-master/README.ja.md` と `skills/session-master/SKILL.md` に
  takeover の使い方と拒否条件を書く。SKILL.md の member の手順に「master に届かず、ユーザーが
  引き継ぎを指示したら `session-master takeover --reason "<ユーザー指示の要約>"`」を入れる。

## 限界

takeover は協調的な制御であり、旧 master のプロセスは止めない。旧 master が takeover 後に
`next` を呼ぶと member として Deny される（gate と CLI の既存挙動）。
ユーザーの指示が本当にあったかは CLI からは観測できない（reason は self-declared）。
