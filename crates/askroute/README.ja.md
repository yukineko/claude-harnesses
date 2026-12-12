# askroute

最終回答が人間への質問・判断依頼を散文で残し、そのターンに `AskUserQuestion` が無いときだけ Stop を block する hook（F8, backlog 40f996a5）。

- `askroute stop` — Stop hook。判定不能（payload/transcript が読めない、ターン境界を決められない、未閉じの fence/「」）は block（fail-closed）。`harness_core::gate::run::run_guarded` 配下。
- 判定: fenced code・blockquote・インラインコード・「」『』引用は構造的に除外し、残りを `data/vocab.toml` の固定語彙（行末の疑問符、「決めてほしいこと」等の見出し）で判定する。語彙はコードでなくデータ。誤検知は RED + 修正で直す。
- 再入: `~/.askroute/state/<session>.block` が自分の直前 block を示し、`stop_hook_active` の再入は `systemMessage` 付き allow（有界）。
