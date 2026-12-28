## (c) RED — 要件ごとに失敗するテストを作る

**並列に回す。** まず `fde run next` を読み、`parallel.red` に並んだ要件を 1 つのバッチとして扱う。
要件ごとにテスト agent を 1 体ずつ、**同じメッセージ**で起動する(Task を 1 つずつ別のメッセージで呼ばず、まとめて発行する)。
各 agent は自分の要件のテストだけを書き、`fde evidence` は実行しない。**全員が終わる**まで待ち、テストが target root に揃ってから、
独立な要件の `fde evidence red` を要件ごとに別の Bash 呼び出しとして、また**同じメッセージ**で発行する(同時に走ってよい)。
ある要件が他の要件の RED を待つ必要はない。`parallel.red` が空になるまでバッチを繰り返す(バッチごとに `fde run next` を読み直す)。
ただし `tdd red` / `tdd oracle` は 1 つずつ実行する(tdd が並行呼び出しで安全かは未確認。安全でないと主張するのではなく、未確認の制限として扱う)。

**バッチの境界(誰も target root を動かさない)。** 最初の `fde evidence` を発行してから最後の CMD が戻るまでの間、
オーケストレータも worker もテスト agent も、target root で commit・merge・checkout・reset・編集をしない(誰もしない)。
(c) のテスト agent が書き込むのは RED バッチを発行する前だけで、(d) の実装者が編集する場所は自分の condukt worktree であり target root ではない。
CMD の実行中に HEAD が変わると `fde evidence` は exit 2 で何も記録しないので(不変条件 6)、バッチ中の 1 回の commit が他の要件の記録まで無効にする。
拒否された記録は回避せず、バッチが終わってから取り直す。

各 `[[requirement]]` について:

1. **テスト agent**(Task で起動、実装はさせない。起動は `model: sonnet` で行う。modelguard がそれ以外のモデルでの起動を deny する)に、`acceptance` を突くテストを target 内に書かせる。
2. テストコマンド `CMD` を 1 つ決め、以後この要件では同じ文字列を使う。
3. `fde evidence red --req <REQ-ID> --cmd '<CMD>' [TARGET]` — fde が target root で `CMD` を実行し、
   **終了ステータスが非 0 のときだけ** RED を記録する(0 なら exit 1 で拒否)。
   `--tdd-task <TASK>`(任意、green のみ参照): CMD 通過後・記録前に `tdd oracle --task TASK` を実行し、exit 0 のときだけ `tdd_task` 付きで GREEN を記録する(exit 1 は拒否 exit 1、判定不能・tdd 不在は exit 2、いずれも記録なし)。`fde report` が `tdd: TASK` を出す。
   `--author <ID>`(任意、red|green|pass 共通)で記録者を残す。GREEN の author が現エポックの同 CMD の RED の author と同じなら exit 1 で拒否し、空 author は exit 2。author が無い記録は `fde report` に `author: unknown` と出る。
   `CMD` は macOS の `sandbox-exec`、Linux(WSL)の `bwrap`(固定パス `/usr/bin/bwrap` `/bin/bwrap` のみ、PATH 探索なし)で**書き込みを閉じ込めて**実行される(spec `fde-evidence-confine`。
   `evidence green|pass` も同じ)。書き込めるのは target root・fde が CMD ごとに作る私有 `$TMPDIR`
   (実行後に削除)・`/dev/null`・`/dev/tty`・`$CARGO_TARGET_DIR`(設定時)・cargo/rustup の registry / git /
   toolchain(`$CARGO_HOME/{registry,git}` と `$RUSTUP_HOME`、未設定なら `$HOME/.cargo/{registry,git}` と
   `$HOME/.rustup`)だけで、それ以外(親の `$TMPDIR`・`/private/tmp`・`/private/var/folders`・`$HOME` など)
   への書き込みは拒否される。読み取りとネットワークは制限しない。
   - 一時ファイルは **`mktemp -p "$TMPDIR"`** で作る。素の `mktemp` は macOS では `/var/folders/<user>/T` に
     書くため拒否されて失敗する。
   - 拒否された書き込みは CMD の環境の一部として扱われ、CMD の終了ステータスがそのまま判定される
     (RED なら非 0 として記録されうる。GREEN / PASS なら exit 1 の拒否)。書き込み拒否で RED を取らないよう、
     テストが閉じ込めの外に書いていないか確認する。
   - 各 CMD の前に毎回 preflight が走る(macOS は `sandbox-exec -p <profile> /usr/bin/true`、Linux は bwrap で
     `/usr/bin/true` の起動と「許可リスト外への書き込みが失敗すること」)。launcher が無い・起動できない・probe が
     非 0・許可外に書けてしまう・macOS でも Linux でもないときは CMD を実行せず、何も記録せず exit 2(判定不能、
     理由は stderr)。bwrap が存在しない経路は未観測(テストしていない)。閉じ込めを無効化する env var / flag は無い。
     Linux では存在しない許可リスト項目(未作成の `$CARGO_TARGET_DIR` 等)は除外されるので CMD から作れない。
4. tdd の RED / F→P オラクルも同じ `CMD` で残す:
   `tdd red --task <spec-id>-<REQ-ID> --cmd '<CMD>' --author <test-agent-id>`
   (tdd の証跡は tdd の `proof_dir`、既定 `.tdd` に書かれる)。tdd は `CMD` を自分の cwd で実行し、
   fde は target root で実行する。両者で同じ結果になるよう、`CMD` は実行場所に依存しない形にする。
5. テストが最初から通る(=既に適合している)要件は RED にせず、
   `fde evidence pass --req <REQ-ID> --cmd '<CMD>' [TARGET]` で「適合済み」として記録する。
   RED を記録した要件に PASS は付けられない(exit 1)。**PASS だけでは要件は完了にならない**(2026-11-04 のユーザー
   裁定。verify も report も 1)。完了させるには、その要件を突いて失敗するテストで RED を取り、GREEN まで回す
   (PASS → RED → GREEN は完了)。

## (d) fix — 実装を委譲する

**並列に回す。** `fde run next` の `parallel.green` に並んだ要件を 1 つのバッチとして扱い、要件ごとに別の実装者
(テスト agent とは別の agent。不変条件 5)を割り当てる。計画されたファイルが重なる、または不明な要件は、それぞれの worktree
(condukt が作る別の worktree)で実装する。condukt の解析でファイルが互いに素と示された要件だけが 1 つの worktree を共有してよい。
実装者は同時に走らせる。各要件の修正は target root に統合して**コミット**してから GREEN を記録する(従来の規則のまま)。
バッチの修正をすべて統合してコミットしてから、独立な要件の `fde evidence green` を要件ごとに別の Bash 呼び出しとして
**同じメッセージ**で発行し、全 CMD が戻るまで target root を誰も動かさない((c) の「バッチの境界」)。
バッチごとに `fde run next` を読み直し、`parallel` の 2 つのキーがどちらも空になるまで繰り返す。
`tdd green` / `tdd oracle` は 1 つずつ実行する。

**`parallel` が空でも納品可能とは限らない。** 空は「今バッチにできる要件が無い」だけを意味する。dirty な tree で取った GREEN は
コミット後に取り直す必要があり、これは `parallel` に現れない。報告の前に `fde report` を見て `dirty` が無いことを確かめる。

1. 実装は `condukt` / `condukt-loop` に委譲し、target の worktree で行う。**テスト agent とは別の agent** にする。実装 agent も `model: sonnet` で起動する(modelguard がそれ以外のモデルでの起動を deny する)。
   証跡の `CMD` に使うテストは、自分で `fde evidence red|green|pass` を実行してはならない(入れ子の sandbox-exec は
   `sandbox_apply: Operation not permitted` で拒否される)。台帳は直接用意(seed)する。
2. fde は `CMD` を **target root** で実行するので、修正を target root の作業ツリーに統合してから記録する。
   統合は**コミットしてから** GREEN を記録する(必須): 未コミットの変更がある(dirty な)tree で取った記録も
   数えられ、`fde report` に `dirty` と出るが、その状態はコミットからは再現できず、**RED を記録した CMD の最後の GREEN が dirty だと
   `fde deliver` が納品文書を書かない**(exit 1)。dirty な GREEN を取ってしまったら、コミットしてから同じ CMD の GREEN を取り直す
   (後の clean な GREEN が dirty な GREEN を解消する)。
3. `fde evidence green --req <REQ-ID> --cmd '<CMD>' [TARGET]` — RED と**同じ `CMD`**。同じ要件・同じ `CMD` の RED が無ければ exit 1。
4. tdd 側: `tdd green --task <spec-id>-<REQ-ID> --cmd '<CMD>' --author <impl-agent-id> --strict-separation`、
   続けて `tdd oracle --task <spec-id>-<REQ-ID>`(exit 0 = 有効な Fail→Pass。1 は不成立、2 は読めない=止めて聞く)。

### 失敗したら: `fde run next` / `fde run classify`(R3)

`fde run next [TARGET]` は今の phase(`begin|ratify|red|green|report`)を JSON で返す。批准前でも単独の呼び出しならゲートが許可する。
`fde evidence` が失敗したら、その stdout+stderr をファイルに採取し、
`fde run classify --req <REQ-ID> --exit-code <N> --output-file <FILE> [TARGET]` を実行して `action` に従う(fde は agent を起動しない。
動くのはあなた):

- `retry`(env): 環境を直して同じ `fde evidence` を再試行する。
- `add-assumption`(spec): spec に仮定を追加し、人間に再批准を求める(自分で `fde ratify` しない)。
- `run-elsewhere`(env-mismatch): 要件が `platforms` で宣言した OS に今の OS が無い(CMD は実行されず記録もされない)。宣言した OS の環境で実行する。ここでは直そうとしない。
- `send-back-to-condukt`(impl): condukt に差し戻して実装を直す。
- `file-backlog`(harness): `revise_target` を添えて backlog に起票する。迂回しない。
- `shrink`: 同じ失敗が 3 回続いた。問題(要件・CMD)を小さくする。
- `ask`(undetermined): 分類できない。出力を逐語で人間に見せて聞く。

成功したら `fde run classify --success --req <REQ-ID>`(`fde evidence green|pass` の成功でも自動でリセットされる)。
classify は state を書くので、批准前は gate が拒否する。

### 停滞を見つける: `fde run stall [TARGET]`(fde-t8)

無人で回しているとき、止まっている target を見つけるために `fde run stall [TARGET]` を読む(監督用。検出と表示だけで、再開も予算の上限もしない)。
JSON `{"stalled", "reasons", "last_progress_at", "idle_limit_secs"}` を返し、終了コードは 0 = 停滞なし(完了済みも 0)、1 = 停滞あり、2 = 判定不能。
停滞は 2 種類で、`idle` は最後の進捗(登録時刻と現 epoch の RED・GREEN・PASS の記録時刻の新しい方)から idle 上限を超えた状態、
`repeated_failure` は `fde run classify` の連続失敗が現 epoch で shrink の回数に達した状態(直近の 1 要件だけが見える)。
`idle` の上限は既定 3600 秒で、人間が target.toml の `[stall] idle_secs`(300〜86400 の整数)で変える。範囲外・整数でない値は判定不能になり、既定値には倒れない。
判定不能(未登録・台帳や streak が壊れている・時刻が取れない・進捗が未来、など)を「停滞なし」と読んではいけない。
`fde report` は未完了の target に `停滞:` の行を出し、`fde stop-gate` の block 理由にも同じ行が入る。
