# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: `session-562eca5f`
- 仕様 ID: `prepush-delegated-hint`
- 仕様 fingerprint (sha256 の全 64 桁): `45292593225b71ac0198c8ea9904024f07042c1c074fee94adae15bf45015d0e`
- 仕様の証跡 ID: SPEC-45292593225b

## 3. 試験項目

### R1

- 要件文 (SPEC-45292593225b-R1): ``grant が無く main への push を block するとき、アカウントのホーム（getpwuid の pw_dir。$HOME ではない）の `.fde/push.toml` の `remotes` に push 先の remote URL（pre-push の第 2 引数）が完全一致で含まれ、`.fde/push-human.toml` が無いなら、pre-push は main の ref 行ごと（全ゼロ sha の削除行を除く）に委任経路を stderr で案内する。案内は `fde push-grant --delegated --verdict <FILE> <remote-url> refs/heads/main <sha>`（remote URL と sha は実際の値）、push の権限を AskUserQuestion で人間に聞かないこと、委任の前提（verdict は spec 作成者と別の agent の検証結果で author≠verifier・findings 非空で全件 resolved、target の外に置く／fde push-grant は review entry を先に記録する／sha はリポジトリの refs/heads/main と一致）を含む。block する判定（exit 1）は変えない。案内の分岐は env -i で呼ぶ check-push-grant.py の外、hook 本体の then ブロック内の stderr 出力だけで行う。``
- 受入基準:
  1. ``案内用のホームをテスト用の環境変数 `PREPUSH_HINT_HOME`（案内文の分岐にだけ使い、block/allow の判定や check-push-grant.py には渡さない）で一時ディレクトリに向け、その `.fde/push.toml` に `remotes = ["<url>"]` を置き、grant の無い main への push の ref 行を stdin に与えて .githooks/pre-push を実行すると、exit は 1 で、stderr に `fde push-grant --delegated`、その `<url>`、push する sha を含み、`ask the human with AskUserQuestion` を含まない`` (SPEC-45292593225b-R1-A1)
  2. ``同じ条件で stderr は、人間に push の許可を聞かない旨（`do not ask` または `聞かない`）と、verdict の前提（`author` と `verifier`）と review entry（`review`）に触れる`` (SPEC-45292593225b-R1-A2)
  3. `main の ref 行が 2 本以上ある push では、全ゼロでない各 sha について委任の案内が出る` (SPEC-45292593225b-R1-A3)
  4. ``main の削除（local sha が全ゼロ）の ref 行には委任の案内を出さず、その行は従来の `[push-grant ...]` marker の Ask 案内になる`` (SPEC-45292593225b-R1-A4)
  5. `` `PREPUSH_HINT_HOME` が未設定のときは pwd.getpwuid(os.getuid()).pw_dir の `.fde/` を読む（$HOME を変えても読む場所は変わらない） `` (SPEC-45292593225b-R1-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `python3 -m pytest -q scripts/test_prepush_delegated_hint_r1_20261222.py` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-45292593225b-R2): ``push.toml が無い・読めない・通常ファイルでない（symlink 等）・64 KiB 超・TOML として壊れている・`remotes` が文字列の配列でない・`remotes` に push 先が無い、push-human.toml が存在する（中身・読めるかを問わない）、または案内の分岐そのものが失敗したときは、従来どおり AskUserQuestion の手順（marker `[push-grant ...]` とラベル `push を許可する`）を案内し、委任経路を案内しない（判定不能は人間の経路＝制限側）。``
- 受入基準:
  1. ``push.toml が無いとき、stderr は従来の `ask the human with AskUserQuestion` と `[push-grant <url> refs/heads/main <sha>]` を含み、`fde push-grant --delegated` を含まない`` (SPEC-45292593225b-R2-A1)
  2. ``push.toml が壊れた TOML・symlink・`remotes` に別の URL だけ・`remotes` が文字列でない、のそれぞれで同じく Ask の案内で `fde push-grant --delegated` を含まない`` (SPEC-45292593225b-R2-A2)
  3. ``push-human.toml が存在するとき（`push = "human"` でも空でも）、push.toml に URL があっても Ask の案内になる`` (SPEC-45292593225b-R2-A3)
  4. `どの場合も exit は 1（block の判定は変わらない）` (SPEC-45292593225b-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `python3 -m pytest -q scripts/test_prepush_delegated_hint_r2_20261222.py` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-45292593225b-R3): `grant がある push の判定、main 以外の ref の push、check-push-grant.py の判定は変えない（回帰ガード）。`
- 受入基準:
  1. `既存の scripts/test_check_push_grant.py、scripts/test_pre_push_grant_wiring.py、scripts/test_push_grant_question.py が通る` (SPEC-45292593225b-R3-A1)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):

### R4

- 要件文 (SPEC-45292593225b-R4): `案内の変更と同じ commit で、.githooks/pre-push の冒頭コメントの push-grant step の説明に、push.toml があるときは委任経路を案内する旨と、案内は判定を変えない旨を書く。`
- 受入基準:
  1. ``.githooks/pre-push の push-grant step のコメント（`# The push-grant step` の段落）に `push.toml` と `--delegated` の両方が書かれている`` (SPEC-45292593225b-R4-A1)
  2. ``同じ段落に、案内は block の判定を変えない旨（`does not change` / `判定は変えない` / `still blocks` のいずれか）が書かれている`` (SPEC-45292593225b-R4-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `python3 -m pytest -q scripts/test_prepush_delegated_hint_r4_docs_20261222.py` (失敗確認 EV-4 / 合格確認 EV-8)
