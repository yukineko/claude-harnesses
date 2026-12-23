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

- 対象リポジトリ: `fde-t14`
- 仕様 ID: `fde-t14`
- 仕様 fingerprint (sha256 の全 64 桁): `a33dec28afe3760f80a821a206e9f3d280b5eb575201310fefe7139e940ca290`
- 仕様の証跡 ID: SPEC-a33dec28afe3

## 3. 試験項目

### R1

- 要件文 (SPEC-a33dec28afe3-R1): ``fde stop-gate は、Stop hook の payload の `background_tasks` が 1 件以上の配列であるとき、この session が持つ未完了 target（親が自分で登録したものを含む）を理由に block せず、systemMessage の通知（advisory）だけを出す。`background_tasks` が空配列なら従来どおり block する。`background_tasks` が無い・配列でない・壊れている（判定不能）ときも block する（制限側）。advisory に落としたことは毎回 state dir の ledger に記録する。``
- 受入基準:
  1. ``Stop payload に `background_tasks` が 1 件以上あり、owner.json が自 session を指す未完了 target があるとき、stop-gate の stdout は `{"systemMessage": ...}` だけで `decision` を含まず、メッセージに target の root と未完了である旨と background 作業の件数を逐語で含む。`` (SPEC-a33dec28afe3-R1-A1)
  2. ``同じ状況で `background_tasks` が空配列なら、従来と同じ `{"decision":"block", ...}` を返す（現行テストと同一出力）。`` (SPEC-a33dec28afe3-R1-A2)
  3. `` `background_tasks` キーが無い payload、値が配列でない payload（文字列・数値・null・オブジェクト）では block する（各 1 テスト）。 `` (SPEC-a33dec28afe3-R1-A3)
  4. ``advisory に落とした stop は、state dir 配下の ledger（例 `stop-advisory.jsonl`）に session・target root・background_tasks の件数・時刻を 1 行追記する。追記に失敗したら advisory にせず block する（制限側）。`` (SPEC-a33dec28afe3-R1-A4)
  5. ``owner.json が読めない・壊れている場合は `background_tasks` の有無に関わらず従来どおり block する。`` (SPEC-a33dec28afe3-R1-A5)
  6. ``advisory は既存の `Outcome::Notice` 相当として扱い、flow の P-driver が block を返す場合は従来どおり block が優先される（stop_gate.rs の combine の規則を変えない）。stop_gate.rs 冒頭の outcome 表をこの分岐を含むよう同一コミットで更新する。`` (SPEC-a33dec28afe3-R1-A6)
  7. `SubagentStart / SubagentStop の hook は追加しない（自前の実行中 subagent 集合と TTL は持たない）。` (SPEC-a33dec28afe3-R1-A7)
  8. `` `background_tasks` が 1 件以上でも、完了判定が Undetermined（登録済み target の列挙失敗・session_id 欠落・evidence の判定不能）の stop は従来どおり block のまま advisory に落ちない（各 1 テスト） `` (SPEC-a33dec28afe3-R1-A8)
  9. `` `fde report` は、その target について stop-advisory ledger に記録された advisory の件数と最後の時刻を出す（事後確認の窓口） `` (SPEC-a33dec28afe3-R1-A9)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t14_r1_stop_gate_background_tasks` (失敗確認 EV-1 / 合格確認 EV-4)

### R2

- 要件文 (SPEC-a33dec28afe3-R2): `fde gate は引用符付き heredoc（<<'EOF' / <<"EOF" / <<-'EOF' / <<-"EOF"）の本文を Bash の語の解決から外し、同じ行の heredoc 外の語は従来どおり判定する。`
- 受入基準:
  1. ``bashwords の語分割で、`cat > <許可パス> <<'EOF'\n本文に `x` と $HOME と <未批准 target のパス>\nEOF` の本文由来の語は resolve 対象に出ず、backtick・$・target パスが deny/unresolvable の理由にならない（gate 経由で allow になること）。`` (SPEC-a33dec28afe3-R2-A1)
  2. `<<"EOF"、<<-'EOF'、<<-"EOF" でも同様に本文が外れる（各 1 テスト）。` (SPEC-a33dec28afe3-R2-A2)
  3. ``<<- は終端行の先頭タブを無視して終端判定する（`\tEOF` で終わる）。先頭空白（タブ以外）の `  EOF` は <<- でも終端でない。`` (SPEC-a33dec28afe3-R2-A3)
  4. `引用符無し heredoc（<<EOF）の本文は今どおり語として解決される。同入力の出力が変更前と一致するテストで固定する。` (SPEC-a33dec28afe3-R2-A4)
  5. ``同じコマンド行の heredoc 外の書き込み先（`cat > <未批准 target 内のパス> <<'EOF'`）は deny のまま。終端行の後に続く行の語（`EOF` の次行のコマンド）も従来どおり判定される。`` (SPEC-a33dec28afe3-R2-A5)
  6. `bashwords.rs 冒頭 doc の限界記述「here-doc bodies (lexed as words like the rest of the command)」を、引用符付きは外す・引用符無しは従来、と同一コミットで修正する。` (SPEC-a33dec28afe3-R2-A6)
  7. `` `<<` を含むが heredoc ではない形（引用符の中の `<<'EOF'`、`# <<'EOF'` のコメント、`$((1<<3))`）の後続行は従来どおり語として判定される（各 1 テスト。後続行の未批准 target への書き込みが deny のまま） `` (SPEC-a33dec28afe3-R2-A7)
  8. `終端行が見つからない引用符付き heredoc は本文を外さず、従来どおり語として判定する（制限側）` (SPEC-a33dec28afe3-R2-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261214_t14_r2_gate_quoted_heredoc` (失敗確認 EV-2, EV-7 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-a33dec28afe3-R3): `` `fde wait [TARGET] [--timeout SECS]` を、状態を読むだけのポーリング形として新設し、fde gate は単独呼び出しを未批准 target でも常に allow する。 ``
- 受入基準:
  1. ``批准済み（`fde status` が 0）の target に対し `fde wait` は即 exit 0。`` (SPEC-a33dec28afe3-R3-A1)
  2. ``未批准の target に `--timeout 0` で呼ぶと exit 1（timeout）。ポーリング中に批准されたら exit 0（状態を途中で批准に変えるテスト）。`` (SPEC-a33dec28afe3-R3-A2)
  3. `target 未登録・状態読み取り不能（壊れた state）では exit 2 で、stderr に理由を出す。0/1 にならない。` (SPEC-a33dec28afe3-R3-A3)
  4. `timeout 既定は 600 秒、ポーリング間隔は 2 秒（定数として存在し、テストで定数値を検証）。--timeout 非数・負は exit 2。` (SPEC-a33dec28afe3-R3-A4)
  5. `wait 実行の前後で state dir と target の全ファイルのハッシュが不変（何も書かない）。` (SPEC-a33dec28afe3-R3-A5)
  6. ``gate: `fde wait`、`fde wait <TARGET>`、`fde wait --timeout 30`、`fde wait <TARGET> --timeout 30` の単独の Bash 呼び出しは、未批准 target があっても allow。`` (SPEC-a33dec28afe3-R3-A6)
  7. ``gate: `fde wait && touch x`、`fde wait > f`、`fde wait; rm x`、`echo $(fde wait)` のような連結・リダイレクト・合成は従来の判定（未批准 target 内への書き込みを含めば deny）で、wait だから通る扱いにならない。`` (SPEC-a33dec28afe3-R3-A7)
  8. `main.rs の fde サブコマンド表・README の記述に wait の exit code 0/1/2 が同一コミットで載る。` (SPEC-a33dec28afe3-R3-A8)
  9. ``gate が allow するコマンド語は PATH 解決の `fde` そのもの、またはインストール済み plugin の bin の絶対パスに限る。`./fde wait`、`/tmp/x/fde wait`、環境変数前置（`FDE_STATE_DIR=/x fde wait`）、展開を含む引数は従来の判定に戻る（各 1 テスト）`` (SPEC-a33dec28afe3-R3-A9)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261214_t14_r3_fde_wait` (失敗確認 EV-3 / 合格確認 EV-6)
