## 復旧: 登録済み target が消えた(gone)とき

- 登録済み target のディレクトリが削除されると、`fde status <root>` は exit 1 で stderr に `gone` と出し、
  gate はその元の場所(パス・cwd・root を含む Bash)を `gone` / `fde forget` を理由に拒否する。全語を解決できる
  無関係な作業は止めないが、gate が解決できない語(`$`・バッククォート・グロブ・`{`・`~user`・閉じていない引用符)
  を含む Bash は、元の場所を避けていると示せないので拒否し、理由に Ask 承認経路(`fde forget --by-ask`)を出す(2026-11-04 の
  ユーザー裁定)。
- そのときは、同一プロジェクトで証跡ゼロなら `fde forget <root>` を直接実行する。それ以外(証跡あり・別プロジェクト。root が消えていると deliver 済みかを判定できず gate は拒否する)なら
  AskUserQuestion で聞く(質問文に `[fde-forget <state_key>]` を含め、選択肢は `削除する` / `残す`)。回答が
  `削除する` なら `fde forget --by-ask <root>` を実行する(別経路で state dir を消すのは禁止)。
  人間に `!` コマンドを打たせるのは非常事態だけ。
- 壊れた登録で gate がすべてを拒否している場合も同じく、Ask のあと `fde forget --by-ask [TARGET]` を実行する。
- 登録 root が git repo でなくなった(`.git` が消えた)場合も、同じ手順で `fde forget <root>` / `--by-ask` で消せる
  (git が解決できないときは root の正規化パスで key を引く)。
