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

- 対象リポジトリ: `fde-t11`
- 仕様 ID: `fde-t11`
- 仕様 fingerprint (sha256 の全 64 桁): `855de4721c60883c0b44bc00a9d3578fa8630018c932dbee84c1954fae2a72c4`
- 仕様の証跡 ID: SPEC-855de4721c60

## 3. 試験項目

### R1

- 要件文 (SPEC-855de4721c60-R1): ``spec の要件は `kind = "smoke"` を持てる（既存の `kind = "guard"` と並ぶ。それ以外の値は従来どおり判定不能）。smoke 要件の完了は通常の要件と同じく RED→GREEN（PASS だけでは完了しない）。smoke 要件の CMD を `fde evidence red|green|pass` が実行するとき、fde は次の枠を持つ: (1) CMD を新しいプロセスグループ（セッション）で実行する。Linux では加えて新しい PID 名前空間で実行する（bwrap の `--unshare-pid`）。PID 名前空間の最初のプロセスが終わると名前空間の全プロセスが終わるので、`setsid` や二重 fork で抜けたプロセスも残らない。macOS（sandbox-exec）ではプロセスグループまでで、`setsid` で抜けたプロセスは止められず検知もできない（既知の限界。文書に書く）。docker など外のデーモンに起動を頼んだものは、どちらの OS でも止まらない（既存の閉じ込めの外の検出と同じ扱い）。(2) 時間の上限: 要件の `timeout_secs`（整数 1〜3600、無ければ 120）。上限を超えたら CMD のプロセスグループ全体を止め、exit 2（判定不能、記録しない）。(3) 直接の子（CMD のシェル）が終わったら、その終了ステータスを確定してから、出力を読み切る**前に**、残ったプロセス（Linux は PID 名前空間、macOS はプロセスグループ）を止める（SIGTERM、2 秒待って残れば SIGKILL）。裏のプロセスが stdout・stderr を握っていても、それで待たされない。止めた後にプロセスグループ（`kill(-pgid, 0)` が ESRCH）または PID 名前空間が空であることを確かめ、空にならなければ exit 2 で記録しない。時間の計測は単調時計で、上限は CMD の開始から後片付けの終わりまでを含む。閉じ込め（書き込みの制限）は通常の CMD と同じ。`timeout_secs` が範囲外・整数でない・smoke でない要件に書かれている は spec の検査で判定不能（begin が exit 2）。``
- 受入基準:
  1. `` `kind = "smoke"` の要件を持つ spec を begin・批准でき、通常の要件と同じく RED→GREEN で完了、PASS だけでは report が 1。 `` (SPEC-855de4721c60-R1-A1)
  2. ``smoke の CMD が、固有の目印を argv に持つプロセスを裏に残す（`sh -c 'exec -a fde-t11-<uuid> sleep 1000' > /dev/null 2>&1 &`）: `fde evidence red` は RED を記録し、fde が戻った時点でホストの /proc/*/cmdline の走査で目印のプロセスが 0 件。GREEN 側（同じ CMD で、終了コードを flag ファイルの有無で変える）も同じ。`` (SPEC-855de4721c60-R1-A2)
  3. ``macOS の後片付けのテストは Mac のテストとして `#[cfg_attr(not(target_os = "macos"), ignore = "macOS only")]`、Linux の PID 名前空間のテストは `#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]`。`` (SPEC-855de4721c60-R1-A3)
  4. ``Linux: smoke の CMD が、テストごとに固有の目印を argv に持つプロセスを `setsid` で裏に残して exit 1（例: `setsid sh -c 'exec -a fde-t11-<uuid> sleep 1000' &` の後 `exit 1`）: RED が記録され、fde が戻った時点で、ホストの /proc/*/cmdline を全走査して目印を持つプロセスが 0 件。PID は名前空間の内側の番号なので使わない。`` (SPEC-855de4721c60-R1-A4)
  5. `対照（目印の走査が本当に見つけることの確認）: 同じ形の CMD を smoke でない通常の要件で実行すると、fde が戻った後もホストの走査で目印のプロセスが 1 件以上見つかる（テストは最後にそれを止める）。` (SPEC-855de4721c60-R1-A5)
  6. ``裏のプロセスが stdout を握る CMD（`sleep 1000 & exit 1`、リダイレクトなし）: fde は上限時間まで待たずに数秒以内に戻り、RED を記録する。`` (SPEC-855de4721c60-R1-A6)
  7. ``smoke の CMD が `sleep 30` で `timeout_secs = 1`: exit 2、記録なし、fde は 30 秒待たずに戻る（数秒以内）、sleep は残っていない。`` (SPEC-855de4721c60-R1-A7)
  8. `` `timeout_secs = 0`、`3601`、`"x"`、smoke でない要件の `timeout_secs`: begin が exit 2（各 1 テスト）。 `` (SPEC-855de4721c60-R1-A8)
  9. `` `kind = "smoke"` で `timeout_secs` を書かない: 上限 120 秒（120 秒より短い CMD は通常どおり記録される）。 `` (SPEC-855de4721c60-R1-A9)
  10. `smoke でない通常の要件の CMD の扱い（プロセスグループ・上限）は変わらない（既存の evidence のテストが通る）。` (SPEC-855de4721c60-R1-A10)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t11_r1_smoke` (失敗確認 EV-1 / 合格確認 EV-4)

### R2

- 要件文 (SPEC-855de4721c60-R2): ``アプリを作る課題では起動確認を完了の条件にする: spec の課題の種類（`type: existing|new|legacy|web|harness` の仮定）が existing・new・legacy・web と明示された spec では、現 epoch で GREEN を持つ smoke 要件が 1 つ以上なければ `fde report` と `fde evidence verify` は完了にしない（report は 1、verify は 1、stderr に `smoke` 要件の GREEN が無い旨）。`fde deliver` は report に従うので拒否される。type が harness の spec と、種類の仮定が無い spec は従来どおり（smoke を要求しない）。ただし種類の仮定が無い spec の report には `起動確認: 課題の種類が無いので smoke を要求していない` の行を出し、同じ文言を完了レビュー entry（report 0 または委任 push-grant の時点で fde が overwatch に記録する、人間の事後確認の窓口）の本文にも入れる（黙って通さない）。判定は report・verify・deliver・stall・stop-gate・push-grant が共有する完了判定の本体（evidence::report）に置き、report の表示だけに置かない。人間は target.toml の `[smoke] required = false` で外せる（モデルは target.toml を書けない）。`[smoke]` の値が bool でない・未知のキーは判定不能（exit 2）。種類の仮定が複数・未知の値なら判定不能（exit 2）。``
- 受入基準:
  1. `type: new の spec で、通常の要件だけが全部 RED→GREEN: report は 1、stderr に smoke の GREEN が無い旨。smoke 要件を足して RED→GREEN にすると report は 0。` (SPEC-855de4721c60-R2-A1)
  2. ``type の仮定が無い spec: smoke 要件が無くても全要件 RED→GREEN なら report は 0 で、report に `起動確認: 課題の種類が無いので smoke を要求していない` の行がある。完了レビュー entry の本文（fake の overwatch に渡された内容、または既存テストが観測している entry の内容）にも同じ文言がある。`` (SPEC-855de4721c60-R2-A2)
  3. ``type: new で smoke の GREEN が無い target は、`fde run stall` の完了判定でも未完了として扱われる（完了済みとして exit 0・stalled false にならない）。`` (SPEC-855de4721c60-R2-A3)
  4. `type: harness の spec: smoke 要件が無くても全要件 RED→GREEN なら report は 0（従来どおり）。` (SPEC-855de4721c60-R2-A4)
  5. ``type: new で target.toml に `[smoke] required = false`: smoke 要件なしで report は 0。`` (SPEC-855de4721c60-R2-A5)
  6. `` `[smoke] required = "no"`、`[smoke] other = 1`: report は 2（各 1 テスト）。 `` (SPEC-855de4721c60-R2-A6)
  7. `smoke 要件はあるが PASS だけ: 完了しない（report 1）。` (SPEC-855de4721c60-R2-A7)
  8. `evidence verify も report と同じ判定（type: new で smoke の GREEN なし → 1）。` (SPEC-855de4721c60-R2-A8)
  9. `既存の fde のテスト（種類の仮定を持たない fixture を含む）が通る。` (SPEC-855de4721c60-R2-A9)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t11_r2_completion` (失敗確認 EV-2 / 合格確認 EV-5)

### R3

- 要件文 (SPEC-855de4721c60-R3): ``表示と文書: `fde report` の要件の一覧で smoke 要件に `smoke` と印を付け、`[smoke] required = false` で外したときは `起動確認: 人間が外した (target.toml)` の行を出す。crates/fde/README.ja.md、skills/fde/SKILL.md、skills/loop/SKILL.md に、smoke 要件の書き方（例: サーバを裏で起動し、待ってから curl で確かめる。後片付けは fde がする）、`timeout_secs`、アプリの課題では smoke の GREEN が完了条件であること、`[smoke] required` を書く。``
- 受入基準:
  1. ``smoke 要件を持つ target の report で、その要件の行に `smoke` がある。`` (SPEC-855de4721c60-R3-A1)
  2. `` `[smoke] required = false` の target の report に `起動確認: 人間が外した` がある。 `` (SPEC-855de4721c60-R3-A2)
  3. ``README.ja.md・SKILL.md・loop の SKILL.md に `kind = "smoke"` と `timeout_secs` がある。SKILL.md の同じ段落に `smoke` と `curl` がある。`` (SPEC-855de4721c60-R3-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t11_r3_display_docs` (失敗確認 EV-3 / 合格確認 EV-6)
