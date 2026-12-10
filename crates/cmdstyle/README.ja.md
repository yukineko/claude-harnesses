# cmdstyle

Claude が書く前に、Bash コマンドを短く単純に保つよう指示する。指示を入れるだけで、コマンドの判定も block もしない。書かれたコマンドを断るのは blastguard の仕事。

## 動作

| hook | コマンド | 効果 |
|---|---|---|
| `SessionStart`（起動・再開・clear・compact 後） | `cmdstyle session-start` | 指示文を `hookSpecificOutput.additionalContext` で返す |
| `SubagentStart` | `cmdstyle subagent-start` | 同じ指示文をサブ agent の会話の冒頭に入れる（コマンドの大半はサブ agent が書く） |

文面は `guidance.txt` の 1 か所（`include_str!` で埋め込み。10 行以内・1200 文字以内、`tests/guidance.rs` が検査）。

## 失敗時の挙動

入力が読めない・JSON でないときも出力は変わらず、指示は注入され、stderr に `cmdstyle:` の行を出して exit 0。未知のサブコマンドは exit 2。launcher がホスト用バイナリを見つけられないときは、指示が注入されなかったと伝える `systemMessage` を付けて exit 0。

## テスト

`cargo test -p cmdstyle --test guidance`
