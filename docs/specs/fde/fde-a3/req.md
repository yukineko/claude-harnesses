# fde 回帰ベースライン (DESIGN-client-delivery A3)

target は harness の crates/fde（Rust）。fde は批准前後で「既存テストが退行していないか」を見られない。
批准時に既存テスト群の結果を記録し、GREEN 後に比較して、批准時に通っていたテストが落ちたら report を非 0 にする。

要件:
- R1: `fde baseline --cmd '<CMD>' [TARGET]` を新設。fde が evidence と同じ実行器で target root で CMD を実行し、
  CMD の出力から `test <name> ... ok` / `... FAILED` 行(cargo test 形式)を解析して、
  合格テスト名の集合と CMD の終了ステータスを state dir の target 配下に baseline 記録として保存する(批准済み target のみ。
  現在の ratified HEAD と CMD を記録に残す)。記録できた時だけ exit 0。未批准・CMD 実行不能・出力が解析不能(合格テスト0件かつ終了0)は exit 非 0 で何も書かない(判定不能は制限側)。
- R2: `fde report` は baseline 記録がある場合、report 評価時に同じ CMD を再実行し、記録時に ok だったテストが今は ok でないもの(FAILED または消失)を
  「回帰ベースライン: 退行」として逐語で列挙し、退行が 1 件でもあれば report の終了コードを非 0 にする(既に非 0 なら据え置き)。
  再実行が実行不能・解析不能なら判定不能として非 0(exit 2 相当、黙って 0 にしない)。退行無しなら「回帰ベースライン: 退行なし (N 件比較)」と出す。
- R3: baseline 記録が無いとき `fde report` は「回帰ベースライン: 未設定」と明示し、終了コードは従来のまま(未設定は退行ではないが、黙らない)。

仮定: ベースライン CMD は人間が target.toml に書くのではなくモデルが `fde baseline` で与える(閉じ込め・gate は evidence の CMD と同じ扱い)。
CMD は target 内の cargo test 系を想定し、出力形式は libtest の `test X ... ok`。
課題の種類は harness。
