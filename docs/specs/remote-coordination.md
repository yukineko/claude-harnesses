# remote-coordination — リモート MCP による Ask 中継とマシン間連携

- 状態: 設計（コードなし）。2026-12-22 ユーザー目標への応答。`docs/goals/remote-coordination-20261222.md`（逐語の目標と AskUserQuestion の裁定）が一次資料。
  順序は「fde の多重化 → やりたいことリスト → MCP での外部連携」の 3 番目（前 2 つは実装済み: `docs/specs/fde-multiplex.md` §11、`docs/specs/wants-list.md` §9）。
- この文書の「事実」は下の引用で観測したものだけ。観測していない部分は §10 に「未測定」と書く。
- 用語: **ask** = `~/.backlog/asks/<slug>/<ask-id>.json` の 1 件（fde-multiplex §4.1）。**マシン** = 1 台の PC / VPS 上の harness 実行環境。
  **人間** = 操作者 1 人（ユーザー裁定）。**relay** = 自分の VPS 上の MCP サーバ。

## 1. 目標

ユーザー目標（2026-12-22・逐語。`docs/goals/remote-coordination-20261222.md`）:

- 「外部にmcpサーバを設置し、他のserverでの作業とかを同期したり連携したり許諾したりすることは可能だろうか」
- 「gateは止まってもいい、Askは処理したい、なにより止まらないことが大事。」
- 「操作する人間は一人であることを前提にする、認証は個人とし、個人の範囲で複数のマシンで処理をすすめられるようにしたい、それはpunlic ipごしでもやりたい」

裁定（同ファイル、AskUserQuestion）: relay は**自分の VPS**／鍵は**マシンごとの鍵を 1 人に束ねる**／リモートで答えてよい Ask は**すべて**。

「止まらない」の操作的定義（テストで観測できる形）:

1. マシン A の ask に答えるために人間が A の前にいる必要がない。**任意のマシン／端末**から答えられ、A は答えを受けて再開できる。
2. relay が落ちている・到達できない・遅い間も、**各マシンのローカル動作は 1 サイクルも遅れない**（fde-multiplex §1 の定義をそのまま保つ）。
3. 到達できないときに失うのは「リモートから答えられること」だけ。ローカルで答える経路（`AskUserQuestion` / `[mux-ask]` hook）は常に残る。

## 2. 範囲外（やらないこと。後で足すなら別の裁定）

- **gate の判定をマシンの外へ出さない。** relay は ask・answer・キューの鏡・状態を**運ぶ**だけ。push grant を出すこと、block されている gate を allow に
  変えること、`ratify` を成立させることを relay 自身は決して行わない。判定は各マシンの local gate が下す（`CLAUDE.md` §7）。
  relay の回答を gate が「信用する」経路を作らない。gate が受け取るのは**ローカルで署名検証を通った人間の回答**だけ（§4.3）。
- relay が無いと成立しない設計にしない（`CLAUDE.md` §7「外部依存を入れる前に外せることを先に確認」）。relay はユーザーが VPS ごと撤去でき、
  撤去後もローカル動作は無変更で動く（これを R6 のテストにする）。
- 複数の人間・組織・権限階層（操作者は 1 人。ACL を持たない）。
- 同一リポジトリの task を複数マシンで**同時に claim する**共有キュー（claim の分散合意）。第 1 段は鏡（読み取り専用）まで（§6・§9 R9 で後段扱い）。
- relay からマシンへのコマンド実行（task 投入・コード実行）。第 1 段では行わない。

## 3. 観測: 既にあるもの（設計の足場）

- ask のストアと park: `crates/backlog/src/ask.rs:9`「Store: `~/.backlog/asks/<project-slug>/<task-id>-<nanos>.json`, one JSON record per ask」、
  フィールドは `:11-19` の `task_id` / `question`（verbatim）/ `status` = `"open"` | `"answered"` / `answer` / `parked_by` / `parked_at` / `consumed_at`。
  **`options` を保持するフィールドは `ask.rs` 冒頭の列挙には無い**（fde-multiplex §4.1 の設計文には `options` / `fingerprint` があるが、実装の列挙と食い違う。§10 U1）。
- 回答は model が書けない: `ask.rs:13-14`「`answer` (set by the PostToolUse hook, never by a model-writable CLI — spec §4.3)」。
- 回答 hook: `crates/fde/src/ask.rs:487-491`「`answered` only when the fingerprint matches the stored question, the record is `open`, and the answer equals
  one option label of that question exactly; anything else writes nothing」。`:494` のとおり fingerprint は `mux_fingerprint(stored_q)`（質問文の SHA-256 先頭 12 hex）で、
  **選択肢ラベルは fingerprint の対象外**。ラベルの照合先は hook が受け取った `tool_input` の選択肢（`:503-508`）であって保存済みレコードではない。
- 書き込みは atomic: `fde/src/ask.rs:517` の `state::write_json_atomic`。ask store が読めないときは fail-closed（`ask.rs:21-24` の冒頭節、
  `crates/fde/src/p_driver/probes.rs:427` の `scan_open_asks` は Unknown を返し、stop-gate は block する: fde-multiplex §6 罠 3）。
- 再開順: `next --claim` は open な ask を持つ task を返さず、`answered` を新規より先に返す（fde-multiplex §4.1）。
- 他の回答 marker: `[fde-ratify <state_key> <fp>]`（批准）、push grant、forget（`crates/fde/src/ask.rs` の `markers` / `push_grant_markers` / `forget_markers`）。
  push grant は `fde push-grant --delegated` が git の事実を別に機械判定する（`CLAUDE.md` §2 例外）。
- wants/queue/driver 状態は backlog の CLI で読める: `backlog list` / `backlog want …` / `backlog driver …`（`docs/specs/wants-list.md` §4、`crates/backlog/src/driver.rs`）。

## 4. アーキテクチャ

```
 人間の端末(任意) ──MCP/HTTPS──▶  relay (自分の VPS)  ◀──HTTPS(署名付きリクエスト)── マシン A, B, …
   (人間の署名鍵で回答に署名)       asks / answers / mirror を中継・保管        (各マシンが outbox で publish、inbox で fetch)
                                   ※ 判定しない                                  ※ 回答は**ローカルで署名検証してから**適用
```

### 4.1 信頼の根（trust root）はローカルにある

- 各マシンは `/etc/harness/remote/trusted-keys`（§14 で root 所有の置き場へ移した。当初は `~/.harness/remote/` 下の仮称だった）に「この人間の**回答署名鍵**の公開鍵」と「この人間の**マシン鍵**の公開鍵」を持つ。回答を受理する根拠はこのファイルだけ。
  **relay が教えた鍵は信頼しない**（relay が侵害されても、攻撃者が鍵を足せない）。
- 登録（enrollment）は**人間がそのマシン上で**行う儀式: 公開鍵の fingerprint を人間が目視確認して `trust` する。リモートからの自動登録経路は作らない。
- 失効（revoke）は各マシンのファイルから該当鍵を消すだけで即時有効。失効した鍵の署名は、過去に署名され queue に残っていたものでも適用しない。
  relay 側の鍵一覧は**到達性の絞り込み**（誰の request を受け付けるか）で、失効の正本ではない。
- 鍵は 2 種類に分ける（D1）: **マシン鍵**（マシン↔relay のリクエスト署名。マシンごとに 1 つ。マシンのディスクに置く）と
  **回答署名鍵**（人間が ask に答えるときの署名。人間が操作する端末ごと。**人間の在席を要求する保管**を推奨: ハードウェア鍵のタッチ・生体認証・パスフレーズ）。
  理由: 同じマシンで model が動く以上、ディスク上の鍵は model に読めうる。回答署名鍵がディスクの平文だと「model が自分の ask に自分で答える」を許すので、
  署名に人間の在席操作を挟めない端末の鍵は、回答署名鍵として登録しない（§7 T3）。

### 4.2 リクエスト認証（マシン → relay）

- 全リクエストは TLS（relay は公開 IP 上で TLS 必須。平文は受け付けない）＋マシン鍵による**リクエスト署名**（メソッド・パス・本文ハッシュ・時刻・nonce を署名対象）。
  relay は署名・時刻窓・nonce の重複を検査し、満たさなければ拒否する。URL 秘匿や IP 制限に頼らない（public IP 越しが要件なので、「到達できる」ことは防御にならない）。
- relay の署名検証は `ssh-keygen -Y verify` を **PATH ではなく固定の絶対パス候補**から解決して実行する（`harness_core::remote_sig::ssh_keygen_path` と同じ方針: root 所有・group/world 書込不可・非 symlink・親ディレクトリ連鎖も検査）。通る候補が無ければ検証不能として拒否し（制限側）、PATH へ fallback しない（review 110b K2）。
- マシン側は relay の公開鍵（または証明書）を**ピン留め**する。ピンに合わない relay には何も送らない。
- relay は「受け付けるマシン鍵」の一覧を持つ。ただしこれは §4.1 のとおり正本ではない。

### 4.3 回答の署名と検証（人間 → relay → マシン）

署名対象（canonical な 1 メッセージ。仮称 `answer-v1`）:
`ask-id` / `question-fp`（質問文＋選択肢全体のダイジェスト。§4.4）/ `answer`（選択肢ラベル逐語）/ `target-machine`（その ask を持つマシン id）/
`nonce`（回答ごとに一意）/ `issued_at` / `expires_at`。

マシンは**次をすべて**満たしたときだけ ask を `answered` にする。1 つでも満たさない・**判定できない**なら何も書かない（`open` のまま。制限側）:

1. 署名が `trusted-keys` の回答署名鍵のどれかで検証できる（鍵が失効していない）。
2. `target-machine` が自分。`ask-id` が自分のストアに実在し、`status` が `open`。
3. `question-fp` がローカルの ask レコードから**ローカルで計算し直した値**と一致（relay が見せた質問文を人間が見て答えた、の改竄検出）。
4. `answer` がローカルに保存された選択肢ラベルのどれかに完全一致（relay が運んだ選択肢ではなく、保存済みの方で照合する）。
5. 現在時刻が `issued_at`〜`expires_at` の内（時計が測れない → 受理しない）、`nonce` が未使用（使用済み nonce の記録が読めない → 受理しない）。
6. 状態遷移は `open → answered` の一方向で、書き込みは既存と同じ atomic 書き込み＋ロックの下の 1 単位（ローカル hook の回答と競合したら先に書いた方だけが勝つ。後者は no-op）。

**D10（2026-12-22 改訂、判断・未検証）**: 適用の入口は `backlog ask apply-signed --answer-file F`（R1 RED 1a10cce88）とし、model が叩ける
CLI であることを許す。根拠: この経路の入力は署名つき回答ファイルだけで、安全性は署名検証（1〜6）が担い、呼び出し元が誰かには依存しない。
`ask.rs:13-14` の規範は「無署名の回答を model が書けない」ことであり、署名必須の入口はそれを破らない。測れないこと: 回答署名鍵が本当に
model から読めない保管にあるか（§4.1 の登録時確認に依存）。元の文: 「適用は model が叩ける CLI にしない（`ask.rs:13-14` と同じ規範）。」
以下は同期プロセス側の記述として残す。常駐の同期プロセス（`SessionStart` / driver サイクルから起動される hook・daemon）だけが書き、
その入力は**署名つきの回答ファイルだけ**。署名は model に偽造できない（回答署名鍵が人間在席の保管にあるため。§4.1）という前提で成立し、
この前提が成り立たない端末では回答署名鍵を登録できない（登録時に保管方式を確認し、確認できなければ拒否）。

### 4.4 質問文＋選択肢の fingerprint

現状の fingerprint は質問文だけの 12 hex（§3）。リモートでは relay が選択肢の説明文を書き換えて人間を誤誘導できるため、署名対象には**質問文と選択肢（label と description）を
含む正規化ダイジェスト**を使う（現行 marker の fp は互換のため残す）。マシンは ask 作成時（park 時）にこのダイジェストを計算して保存する。→ R1 の前提。

### 4.5 relay に到達できないとき

- ローカルは**何も変わらない**: park・claim・fde loop・ローカル回答は relay に依存しない。relay への publish は**非同期の outbox**（ファイル）で、失敗は黙って捨てず outbox に残して再送する。
  同期処理は短い timeout を持ち、timeout・接続失敗は driver のサイクルを遅らせない（別プロセス）。
- リモート回答は**advisory な入力**。到達できない間はリモート回答が届かないだけ（`open` のまま）で、何も許可されない。
- **届いた回答が検証できないなら適用しない**（fail-closed）。検証失敗は黙殺せず、検証失敗件数と理由（逐語）を人間に見える場所（`overwatch review-queue`・SessionStart の
  additionalContext）に出す。
- relay からの応答の欠落・空・パース不能を「ask は無い」「回答は無い」と読まない。mirror 表示では「unknown / 最終同期時刻」と明示する（§6）。
- stop-gate は変えない: relay 不達は stop を block する理由にしない（stop-gate が見るのはローカルの open ask と claim。relay の状態を判定に入れると、外部サービスが
  ゲートを握ることになる＝`CLAUDE.md` §7 違反）。

## 5. データフロー

1. **publish（マシン → relay）**: 同期プロセスが open な ask を署名つきで relay に送る（`ask-id` / `question` / 選択肢 / `question-fp` / 作業ツリー・branch / マシン id / 作成時刻）。
   送るのは ask の公開用の写しで、ローカルのレコードが正本。relay には「ask の取り消し（answered・取り下げ）」も送り、一覧から消えるようにする。
2. **list（人間 → relay、MCP）**: 人間の端末の MCP クライアントが `list_asks`（全マシン横断）を呼ぶ。relay が改竄した内容は §4.3-3 で検出される。
3. **answer（人間の端末）**: 端末が質問と選択肢をダイジェストし直して表示し、人間が選ぶ。端末の署名器が `answer-v1` に署名する。署名は人間在席の操作を要する。
4. **submit（人間 → relay、MCP `submit_answer`）**: 署名済みメッセージを relay が保管する。relay はメッセージの形式と、送り主が enrolled な端末かだけ検査する（意味の判定はしない）。
5. **fetch → verify → apply（マシン）**: 同期プロセスが自分宛の回答を取得し、§4.3 の 6 条件を検証して適用する。適用結果（applied / rejected と理由）を relay に報告するが、
   報告の有無は適用に影響しない。
6. **resume**: 以後は fde-multiplex §4.4 のとおり（`next --claim` が answered を先に返す）。ローカルの回答と同じ状態になるので、再開側に新しい経路は要らない。

## 6. キュー・wants の同期（読み取り専用の鏡が先）

- 各マシンは定期的に**要約スナップショット**を publish する: マシン id・時刻・driver 在席数と slot（`backlog driver …`）・pending / claimed / awaiting-human の件数と task id・
  wants の状態件数。コード・diff・秘密は載せない。
- relay の MCP は `get_status`（マシン別・最終同期時刻つき）を返す。**取得できなかった・古い**マシンは「unknown（最終同期 T）」で表示し、空や 0 と描かない（`CLAUDE.md` §3: 沈黙は問題なしと読まれる）。
- 鏡は表示専用で、ローカルの判断（claim・slot・stop-gate）の入力にしない。入力にした時点でそれは relay への判定委譲になる。
- 書き込み系（リモートからの task / want の追加）と、複数マシンでの共有 claim は後段（§9 R9・R10）。やるときも「署名＋ローカル検証」の同じ枠組みに乗せる。

## 7. 脅威モデル

| ID | 脅威 | 緩和 | 検証 |
|---|---|---|---|
| T1 | relay 侵害で回答を偽造 | 回答署名鍵で署名。trust root はローカル。relay は鍵を足せない | R1 |
| T2 | relay が過去の正当な回答を再送（replay）／別マシン・別 ask へ転用 | nonce 一意・期限・`target-machine`・`ask-id`・fp を署名対象に含める。`answered` は一方向 | R1・R2 |
| T3 | マシン上の model が回答署名鍵を読んで自答 | 回答署名鍵は人間在席の保管のみ登録可。駆動マシンに平文の回答署名鍵を置かない | R3・R8 |
| T4 | relay が質問文・選択肢を書き換えて誤誘導 | 署名対象のダイジェストをローカルで再計算して照合 | R1 |
| T5 | 第三者が public IP に到達してリクエスト／回答を投げる | TLS＋リクエスト署名＋時刻窓＋nonce。到達できても署名できなければ拒否。回答は更に §4.3 | R5 |
| T6 | 盗まれた／紛失したマシン | 該当鍵を他マシンの trusted-keys から削除（即時）。そのマシン鍵でのリクエストは relay でも拒否 | R3 |
| T7 | relay の停止・遅延・誤応答 | ローカル動作は不変。回答は届かないだけ。誤応答は検証で落ちる | R6 |
| T8 | relay による ask 内容の閲覧（機密の質問文） | 第 1 段は**平文**（自分の VPS・TLS）。必要なら人間の公開鍵宛に暗号化（後段）。§11 質問 2 | R10 |
| T9 | 時計のずれ・時計の巻き戻しを使った期限／窓の回避 | 時刻が測れない／窓外は受理しない。nonce 記録は時刻に依存しない重複検出 | R2 |
| T10 | 同期プロセス自体の panic・クラッシュ | 回答を適用しない方に倒れる（`open` のまま）。ローカル動作は別プロセスなので止まらない。検証失敗は可視化 | R4 |
| T11 | 同じ ask へのローカル回答とリモート回答の競合 | 一方向遷移＋ロック下の atomic 書き込み。先着のみ。後者は no-op と記録 | R2 |

## 8. 実装方針の候補（判断で決めた部分。D 記録の対象。§10）

- **署名方式**: OpenSSH の署名（`ssh-keygen -Y sign` / `-Y verify`、namespace 固定）の利用を第一候補（D2）。理由: 新しい暗号実装を書かない・FIDO2 鍵のタッチ要求（`verify-required`）をそのまま使える・
  trusted-keys が `allowed_signers` 形式になる。代替は自前の ed25519 検証（依存を足す）。いずれも R1 の done 条件（§9）は方式に依存しない。
- **置き場**: 新クレート 1 つ（仮称 `relay`: 同期プロセス・trusted-keys・検証・MCP サーバ）。ask レコードへの書き込みは backlog / fde 既存の書き込み経路を共有する（二重実装しない）（D3）。
- **relay サーバ**: 小さな HTTPS サービス＋MCP（HTTP transport）。ストアは追記主体のファイル／SQLite。VPS 上の systemd 1 つ。ユーザーが撤去できる（D4）。
- **通知**: 人間の端末が relay を poll する形を第 1 段とし、push 通知（外部サービス）は advisory として後段（D5）。
- **回答の対象**: まず `[mux-ask]`（park された ask）。同期 `AskUserQuestion` はセッションを止めるため relay から差し込めない。人間が必要な Ask は park する、という fde-multiplex の規範の延長（D6）。
  批准・push grant・forget の回答は R8 以降に、各々のローカル記録関数と gate の機械判定（push は `fde push-grant --delegated` の git 事実判定）を通す形で追加する。

## 9. 段階計画と最初の RED テスト（テスト作者向け。小さい順。実装者は書かない: `CLAUDE.md` §2(a)）

各タスクの done 条件は「テストが観測できる形」。ネットワークは R4 まで一切使わない。

- **R1（local・ネットワーク無し）署名つき回答の検証と適用。** 入力は署名つき回答ファイル・trusted-keys・open な ask レコード。
  done: 次の各ケースで、正しい署名・fp・label・期限・未使用 nonce のときだけ ask が `answered` になり、**それ以外は終了コード非 0 かつレコード無変更**:
  (a) 署名が trusted-keys に無い鍵、(b) 署名の改竄（1 ビット）、(c) `question-fp` 不一致（質問文・選択肢説明の 1 文字の書き換え）、(d) label が保存済み選択肢に無い、
  (e) `target-machine` 違い、(f) 期限切れ／未来の `issued_at`、(g) `ask-id` 不在・既に `answered`、(h) trusted-keys が読めない／空、(i) 検証器の入力が空・パース不能。
  合わせて、ask レコードに選択肢と質問ダイジェストが保存される（U1 の解消）。
- **R2（local）replay・競合。** done: 同じ回答ファイルを 2 回適用すると 2 回目は no-op（非 0 でなくてよいが記録に「replay」）。nonce 記録が読めない・書けないなら適用しない。
  ローカル hook の回答とリモート回答を並行に 2 プロセスで流しても `answered` の `answer` はどちらか一方で、混ざらない（N=8 stress）。時計が測れないなら適用しない。
- **R3（local）trust store と失効。** done: 鍵の enroll は fingerprint を引数に取り、一致しなければ登録しない。失効後は、失効前に署名済みで未適用の回答も適用されない。
  回答署名鍵として「人間在席」を確認できない保管の鍵を登録しようとすると拒否される（確認方法は D2 で決まる。確認できない＝拒否）。
- **R4（local・偽 transport）outbox/inbox と同期プロセス。** transport をファイル／偽サーバに差し替えて、open ask が outbox 経由で publish され、取得した回答が R1〜R2 を通って適用される。
  done: transport が (a) 接続失敗 (b) timeout (c) 空応答 (d) 不正な応答 (e) 途中切断 を返しても、ask・claim・driver の状態が無変更で、outbox が保持され、次回再送される。
  同期プロセスを panic させても ask は無変更（T10）。
- **R5（server）relay の最小実装。** HTTPS＋リクエスト署名＋ MCP の `list_asks` / `submit_answer`。done: 署名なし・不正署名・時刻窓外・nonce 再利用・未 enroll の鍵のリクエストはすべて拒否され、
  何も保存されない。正しい publish→list→submit_answer の往復ができる。**relay が不正な回答を保存した状態**（テスト用に直接ストアへ書く）でも、R1 でマシンが適用しない（T1 の統合テスト）。
- **R6（独立性）relay 不達でもローカルが止まらない。** done: relay を停止／ポートを閉じた状態で、fde-multiplex の既存の多重化テスト（park → 別 task の claim・実行・close）が同じ結果で通り、
  1 サイクルの所要時間が relay 有りの場合と同じ桁（timeout による遅延が driver のサイクルに入らない）。relay を完全に撤去した設定でも同じ。
- **R7（鏡）読み取り専用の status。** done: スナップショットが publish され `get_status` に出る。同期が止まったマシンは「unknown（最終同期 T）」と表示され、0 件・空配列として返らない。
  鏡の内容を変えても、ローカルの `next --claim`・stop-gate の判定が変わらない（鏡が判定入力になっていないことの観測）。
- **R8（人間の端末）署名器と MCP クライアント経路。** 別マシン（のちスマホ）から list → 質問と選択肢の表示 → 署名 → submit → 適用までの 1 往復。
  done: 署名操作に人間の在席操作が要る（なしでは署名が出ない）。表示した質問のダイジェストと署名対象のダイジェストが一致しない場合は署名器が署名を拒否する。
- **R9（他の Ask クラス）** 批准・push grant・forget の回答を同じ枠組みで。done: push grant の回答があっても `fde push-grant --delegated` の git 事実判定が落ちれば grant されない（relay 回答は gate を迂回しない）。
  `ratify = "human"` の target の批准は、署名が人間の回答署名鍵のものであることを要する。
- **R10（後段・要裁定）** 質問内容の暗号化（T8）、push 通知、リモートからの want / task 追加、複数マシンでの共有 claim。いずれも着手前に人間のゴール確認を取る（§11）。

## 10. fail-closed 点・未測定・判断で決めたこと

fail-closed（判定不能は制限側）:

1. 署名・鍵・nonce 記録・時計・ask レコード・trusted-keys のいずれかが読めない／測れない → 回答を適用しない（`open` のまま）。
2. relay への publish が失敗 → outbox に残す。**成功と報告しない**。取得が失敗 → 回答は「無い」ではなく「取得できず」と記録する（鏡も同様に unknown）。
3. 同期プロセスの panic → ask は無変更。ローカル動作は別プロセスのため止まらない。
4. 回答署名鍵の保管方式を確認できない → 登録しない。

未測定（U）:

- **U1** ask レコードに選択肢が保存されているか。`ask.rs` 冒頭の列挙には無い（§3）。保存されていなければ R1 で追加が要る。fde の回答 hook は `tool_input` の選択肢で照合している（`fde/src/ask.rs:503-508`）。
- **U2** MCP クライアント（スマホアプリを含む）が人間在席の署名を出せるか。MCP は通常、署名鍵を持たない。署名器を別アプリ／端末内の小ツールにするのか、MCP クライアント拡張にするのかは未測定。
- **U3** park された ask 以外（同期 `AskUserQuestion` で既にセッションが止まっているもの）をリモートで解く方法。セッションを止めたまま外から差し込む手段は観測していない。第 1 段は対象外。
- **U4** relay を公開 IP に置く運用負荷（証明書更新・ログ・レート制限）。VPS の実環境で測る。

判断で決めたこと（D 候補。**事実ではなく未検証の判断**。測れない・決めてよい可逆な設計判断。事後確認の窓口（`interventions` の D レコード / `overwatch review-queue`）に載せる）:

- **D1** 鍵を「マシン鍵」と「回答署名鍵」の 2 種に分ける（§4.1）。根拠: 同じマシンの model が鍵を読める。
- **D2** 署名方式に OpenSSH 署名を第一候補とする（§8）。測れていない: FIDO2 鍵の在席要求をマシン側で確認する方法。
- **D3** 新クレート 1 つに同居させ、ask の書き込みは既存経路を共有する。
- **D4** relay は小さな自前 HTTPS＋MCP サービス、撤去可能。
- **D5** 通知は第 1 段では poll のみ。
- **D6** 回答対象は park された ask から始め、同期 Ask・他クラスは後段。
- **D7** 第 1 段の ask 内容は平文で relay に置く（自分の VPS・TLS 前提。T8 は後段）。
- **D8** 回答の有効期限の既定は短め（数時間〜1 日。値は R2 で決めて記録）。長期放置の ask は期限切れ→人間が再署名する。
- **D9** 鏡は表示専用で、判断入力にしない（§6）。

## 11. 人間への質問（ゴールだけ・3 件）

1. **スマホから答えることは第 1 段の必須か。** 必須なら R8 のうち「スマホで署名できる署名器」（U2）が前提になり、先に作る。別マシン（PC）から答えられれば足りるなら R1〜R7 を先に完成させる。推奨: 第 1 段は別マシンのみ。
2. **ask の質問文が relay（自分の VPS）に平文で置かれてよいか。** 質問に顧客情報・秘密が含まれる場合は暗号化（T8・R10）を第 1 段に引き上げる。推奨: 平文（自分の VPS・TLS・後段で暗号化）。
3. **複数マシンが同じリポジトリのキューから task を分け合う（共有 claim）のはゴールに入っているか。** 入っていれば別の設計（分散 claim・fail-closed な二重実行の扱い）を要する。
   入っていなければ、各マシンは自分のキューを持ち、relay は鏡と ask 中継だけにする。推奨: 入れない（まず ask 中継を完成させる）。

### 11.1 回答（2026-12-22 ユーザー、AskUserQuestion）

1. スマホ必須か → 「別マシン(PC)のみ (推奨)」。第 1 段は R1〜R7 を先に完成させ、スマホ署名器（U2）は R8 以降。
2. 質問文を relay に平文で置いてよいか → 「平文でよい (推奨)」。D7 を裁定として確定。暗号化は R10。
3. 共有 claim はゴールに入るか → 「入れない (推奨)」。各マシンは自分のキューを持ち、relay は Ask 中継と鏡だけ。

## 12. 進捗（2026-12-22 時点、すべて main に push 済み）

- R1 `backlog ask apply-signed`（OpenSSH 署名・fp・期限・machine-id の検証後にだけ適用）、`ask park --options-file`。
- R2 nonce store（`~/.harness/remote/nonces`。§14 の後も nonce だけはユーザー領域に残る）、同一回答の replay は exit 0 "replay"、適用ロックは flock。
- R3 `backlog remote enroll/revoke/list`（回答鍵と machine 鍵を namespace で分離、失効リスト優先）。
- R4 `backlog remote sync --transport-dir`（outbox/inbox/quarantine）。拒否された回答が残る間は sync が非 0。
- R5 `crates/relay`（非 plugin の bin crate）: 署名付き HTTP、±300s、nonce 永続、MCP `list_asks`/`submit_answer`。
  allowed_signers は namespace 1 つ・principal は単一の有効 id のみ（ワイルドカード等は起動拒否）。
- R6 `backlog remote sync --relay URL`（http は loopback のみ。公開 IP は https を system curl で、`--relay-ca` で CA 固定。
  非 loopback の平文 http は `--allow-insecure-http` なしでは拒否）。
- R7 status 鏡: `PUT /v1/status/<machine>`、MCP `get_status`（古い・未同期は "unknown"、0 件にしない）。
- R8 人間側 CLI `backlog remote asks` / `backlog remote answer`（fp を手元で再計算、ラベル完全一致、既定 TTL 4h）。
  relay の `submit_answer` は同じ ask への再回答で置き換える（D 記録: 期限切れ後の再署名のため）。

判断で決めたこと（D 記録済み）: D10（署名必須の apply CLI は model から呼べてよい）、https は curl 経由、submit_answer の置き換え。
ACK（push 済み）: 適用済み・既に適用済み・置き換えられた回答は sync が relay から削除する（`DELETE /v1/answers|outbox/<machine>/<ask>.json`、自マシンのみ）。
置き換えられた回答は「superseded」と 1 回報告して削除し exit 0。まだ open な ask への拒否は残して非 0。署名検証は not-open 判定より先なので、偽造回答は superseded 扱いにならない。
後回し（p2）追加: ACK が削除する outbox のファイル名は回答ファイル名に基づき、署名済み payload の ask_id に基づかない（信頼された回答鍵が必要。review 0d16 F5）。
後回し（p2）: relay の時計逆行で stale 判定が延びる、quarantine の上限なし、relay への PUT 200 で保存を確認しない、
enroll/revoke の store に lock なし、`--storage presence-required` は自己申告（測れない）。
未着手: スマホ署名器（R8 後段・U2）、他の Ask クラス（R9: 批准・push grant・forget）、VPS への実配備（U4）。

## 13. R9: 他の Ask クラス

状態: 設計＋最初の RED（批准・push grant）。コードなし。ユーザー裁定 §11.1「リモートで答えてよい Ask はすべて」の残りを埋める。
事実は下の `crates/fde/src` の観測だけ。観測していない部分は末尾に「未測定」と書く。

### 13.1 観測: 人間に聞いている Ask クラスと、回答を記録する現行コマンド

どれも対話経路は PostToolUse hook `fde ask-record`（`crates/fde/src/ask.rs` の `record_with`）で、`AskUserQuestion` の質問文に埋めた marker と、
回答がちょうど固定ラベルであることを読んで、ローカルのファイルを書く。回答が無い・ラベル不一致なら何も書かない（無ファイル = 未承認）。

| クラス | 質問文の marker | 回答ラベル | ローカルの記録（対話経路） | 消費側 |
|---|---|---|---|---|
| 批准（`ratify = "human"`） | `[fde-ratify <state_key> <fp> <item>]`（`ask.rs` `markers`） | `批准する`（`APPROVE_LABEL`） | `<state_dir>/targets/<key>/ask-approval.json`（`AskApproval`、`items` に和集合で追加） | `fde ratify --by-ask`（`ratify::ratify_by_ask`） |
| push grant（非 delegated） | `[push-grant <url> <ref> <sha>]`（`ask.rs` `push_grant_markers`。ref は `refs/heads/main` のみ） | `push を許可する`（`PUSH_GRANT_LABEL`） | `$HOME/.fde/push-grants/<sha>-<sha256(ref)>.json`（TTL 3600 秒固定 `PUSH_GRANT_TTL_SECS`） | push の gate（git の事実の再判定は push 時） |
| forget（target の登録削除。CLAUDE.md の delete クラス） | `[fde-forget <state_key>]`（`ask.rs` `forget_markers`） | `削除する`（`FORGET_LABEL`） | `<state_dir>/targets/<key>/forget-approval.json`（`ForgetApproval`、登録の指紋つき） | `fde forget`（`ratify::forget_by_ask`） |
| handover（owner の引き継ぎ） | `[fde-handover <state_key> <session>]`（`owner.rs`） | `引き継ぐ`（`HANDOVER_LABEL`） | `<state_dir>/targets/<key>/handover-approval.json` | `fde run handover --by-ask` |
| mux-ask（`backlog ask park` の ask） | `[mux-ask <id> <fp>]` | 質問の選択肢ラベル | backlog の ask レコード | R1〜R8 で実装済み（本節の対象外） |

§3 が「批准・push grant・forget」と書いていた集合は不完全だった: **handover も人間 Ask クラス**である（観測: `owner.rs:21-22`）。「forget」は §3 の語の意味が
文書上は不明だったが、`fde-forget` marker のこと（= target 登録の削除承認）と読める。ただしこの読みは §3 から確定できず、`fde-forget` が spec の意図と一致するかは
人間への質問に回す（Q-R9-1）。

### 13.2 設計: 回答経路は同じ、最後の局所アクションだけがクラスごとに違う

最小設計（クラスごとに新しい信頼経路を作らない）:

1. **park**: マシンは対話 Ask と同じ質問文（marker 入り）と選択肢を `backlog ask park` で park する（R1 の question_fp 対象）。回答ラベルは上表の固定ラベルを選択肢に含める。
   marker は**質問文の中**にあり、保存レコードの `question` が唯一の情報源になる（署名 payload や argv からクラスのパラメータを取らない）。
2. **回答**: 人間は既存の `backlog remote answer`（R8）で署名する。relay・署名形式・TTL・nonce・失効は R1〜R8 のまま変更しない。
3. **適用**: `backlog ask apply-signed` は今までの検証（§4.3 の 1〜6）を**全部**通した後、ask に**クラス marker があるときだけ**、`ask` を answered にする**前**に
   `fde remote-apply --ask-id <ID> --answer-file <F>` を実行する。exit 0 のときだけ answered にする。非 0・`fde` が起動できない → apply-signed は非 0 で、ask は `open` のまま
   バイト同一（人間は署名し直せる）。marker の無い ask は `fde` を呼ばない（R1 のまま）。
4. **局所アクション**: `fde remote-apply` は
   a. 署名を**プロセス内で**再検証する（共有検証器 `harness_core::remote_sig::verify_answer`。apply-signed と同じ検証で何も書かない・nonce も消費しない。
      `backlog` は呼ばない — PATH 上の `backlog` を差し替える偽装（review b9a5 F1）を閉じるため、ae8db5ca4 で `backlog ask verify-signed` 経由から移した）。
      検証失敗・判定不能は拒否（制限側。`apply-signed` を呼んだのが誰であっても fde は呼び出し元を信用しない: model が `fde remote-apply` を
      直接叩ける前提で、署名の再検証だけが関門になる）。`backlog ask verify-signed` は人間・スクリプト向けの読み取り専用コマンドとして残る。
   b. 保存済みの ask レコード（`$HOME/.backlog/asks/*/<ID>.json`）を読み、`status == open`・payload の `ask-id == --ask-id` を要求し、marker と回答ラベルを**保存側から**取る。
   c. クラス別に、既存のローカル記録関数を**通す**（弱めない）:
      - 批准: `[fde-ratify]` + `批准する`。state_key が登録済み、かつ marker の `fp` が登録 spec の**現在の**指紋に一致すること（古ければ拒否）。書くものは対話経路と同じ
        `ask-approval.json`。1 回の適用 = 1 item（対話経路と同じ per-item の和集合）。
      - push grant: `[push-grant]` + `push を許可する`。**適用時に**ローカルの git の事実を再判定する: cwd のリポジトリで `<ref>` が今も `<sha>` を指すこと
        （指さなければ拒否。新しい sha へ黙って grant し直さない）。書くものは対話経路と同じ grant ファイル、TTL も同じ固定値（署名の期限とは無関係）。
        delegated の grant 判定（`fde push-grant --delegated`）は変更しない。この経路は**非 delegated 経路の人間の対話承認を署名で置き換えるだけ**で、
        `push = "human"` の target では対話承認と同格、delegated target では何も変えない（push 時の gate 判定は従来どおり）。
      - forget: `[fde-forget]` + `削除する`。登録が今も読めて、記録時の登録指紋と一致すること。書くものは `forget-approval.json`。
      - handover: `[fde-handover]` + `引き継ぐ`。`owner.json` の現在の owner が ask 時から変わっていないこと。書くものは `handover-approval.json`。
   d. 回答ラベルが承認ラベルでない（`却下する` 等。D R9-Q2）→ 何も書かず exit 0。apply-signed は ask を answered（answer=そのラベル）として閉じる。

relay は何も変わらない。relay が批准・grant・forget を成立させることはなく（§2）、成立させるのは**ローカルで署名検証を通った回答に対し、ローカルのコマンドが
ローカルの事実を見て**書いた記録だけ。

### 13.3 ローカルに残るもの

- 署名検証（apply-signed と fde 内の `remote_sig::verify_answer` の 2 重。fde は backlog の判定を信用せず自分で再実行する）。
- 各クラスの事実判定: 批准の指紋照合、push の git 事実（ref → sha）、forget の登録指紋、handover の owner。
- 記録の書式と消費側（`ratify --by-ask` 等）。リモート経路は新しい書式を作らず、対話経路と同じファイルを書く。
- relay が落ちている間・回答が無い間は、ローカルの `AskUserQuestion` / hook 経路が今までどおり使える（§1 の 3）。

### 13.4 失敗モード（すべて「記録なし = 制限側」）

| 状況 | 振る舞い |
|---|---|
| 署名の改竄・無署名・期限切れ・失効鍵 | apply-signed が拒否（`fde` は呼ばれない）。fde 直叩きでも fde 内の `remote_sig::verify_answer` が拒否 |
| `backlog` / `fde` が見つからない・起動不能 | 拒否。ask は open のまま |
| 批准: spec が ask 後に変わった（指紋不一致） | 拒否。古い承認を新しい spec に流用しない |
| push grant: ask 後に `<ref>` が動いた（sha 不一致） | 拒否。新しい sha へ黙って grant しない。人間は新しい ask に答え直す |
| 回答ラベルが承認ラベルでない（署名つき却下） | fde は何も書かず exit 0。ask は answered で閉じる（D R9-Q2） |
| ask が open でない・ask-id 不一致・marker 無し | 拒否 |
| 同じ回答の再送 | R2 の nonce で no-op（apply-signed 側）。fde 側の記録は冪等（同じ item・同じ内容の上書き） |
| `fde remote-apply` 成功後、apply-signed の answered 書き込みが失敗 | 記録は残るが ask は open。再試行は冪等な再適用で解消する（D R9-Q3: 局所アクション先、answered は成功後） |

### 13.5 テスト（RED 済みの最初の薄い一片）

- `crates/fde/tests/remote_r9_classes.rs`（13 件・全件 RED。理由は `unrecognized subcommand 'remote-apply'`。非承認ラベルの署名つき却下は exit 0・記録なし = D R9-Q2）: 批准の承認が `ratify --by-ask` に消費できる形で書かれる／
  検証失敗・指紋不一致・ask-id 不一致・ask が open でない・未登録 key・marker 無しは拒否で記録なし（当初の RED は `backlog` 不在も拒否としていたが、検証をプロセス内へ移した ae8db5ca4 以後は PATH 上の `backlog` の有無・成否は判定に影響しないことを `crates/fde/tests/remote_r9_classes.rs` が固定している）／
  push grant は sha 一致で grant ファイルを書き、ref が動いていれば拒否で grant なし・検証失敗で拒否・`批准する` では grant しない・main 以外の ref は拒否。
- `crates/backlog/tests/remote_r9_classes.rs`（7 件。5 件 RED〈署名つき却下で answered になることを含む〉、2 件は既存挙動の回帰ガードとして最初から緑 = 改竄・期限切れ・無署名は `fde` を呼ばずに拒否／marker 無しの ask は `fde` を呼ばない）:
  クラス ask は `fde remote-apply --ask-id <ID> --answer-file <F>` を 1 回呼んでから answered／`fde` が拒否・不在なら ask は open のままバイト同一／`verify-signed` は書かず終了ステータスが判定。
- 今回 RED にしていない: forget・handover（同じ形で足せる。`remote-apply` の骨格が緑になってから）、スマホ署名器、実 relay を通した e2e。

### 13.6 製品判断（コーディネータが D として決定済み。D 参照 R9-Q1-Q4）

以下 4 件は人間への質問だったが、コーディネータが決めて D として記録した（`overwatch review-queue` / 介入台帳で事後確認の対象）。測れたことではなく判断である。

- **Q-R9-1（決定）**: 「forget」は `fde-forget`（target 登録の削除承認）の意味。**handover も対象に含める**。
- **Q-R9-2（決定）**: 署名つきのリモート「却下」（有効な回答で、ラベルが承認ラベルでないもの）は、ask を `answered`（answer=そのラベル）として閉じ、
  クラスの局所アクションは行わない。fde は何も書かない。fde は引き続き 1 回呼ばれ、ラベルを見て記録せず exit 0 で返す。
- **Q-R9-3（決定）**: 順序は「局所アクションを先に実行し、成功後に answered を書く」。answered の書き込みが失敗したら ask は open のまま残り、
  再試行は冪等な再適用になる（§13.4 の「記録あり・ask open」はこの再試行で解消する）。
- **Q-R9-4（決定・改訂 2026-12-23）**: 当初は fde が `backlog ask verify-signed` の終了ステータスに依存する決定だったが、PATH shim による偽装（review b9a5 F1）を受けて検証コードを harness-core（`remote_sig`）へ移し、fde はプロセス内で検証する（ae8db5ca4）。backlog の有無は判定に影響しない。

### 13.7 未測定

- push grant の「git の事実の再判定」を、現行の push 時 gate（`fde push-grant` / gate の sha 照合）と完全に同じ判定にできるか（今回の RED は cwd リポジトリの `<ref>` の sha 一致だけを要求する）。
- 回答署名鍵が model から読めない保管にあるか（§4.1 の登録時確認に依存。R8 から変わらず）。
- `forget` / `handover` の消費側が、リモート経路で書かれた記録を対話経路の記録と区別なく受け取るか（`ask-approval.json` の消費は RED で観測する。他は未観測）。

## 14. 信頼鍵ストアの OS 権限による保護

### 14.1 動機と裁定

3 回のレビュー（verdict-476a.json の H1-H3, H8）が示したとおり、ユーザーのホーム配下にある信頼鍵ストアは**テキストゲートでは守れない**。
model は引用符（`en''roll`）、親ディレクトリ相対パス、インタプリタ経由で同じ書き込みができる。ゲートは「書き込めないこと」を保証できず、
保証できるのは OS の権限だけである。

**ユーザー裁定（2026-12-23、AskUserQuestion、選択肢の逐語）: 「OS 権限を足す (推奨)」。** 内容は、信頼鍵ストアを root 所有・ユーザー書き込み不可にし、
登録（enroll）に sudo を要求し、検証側が所有者とモードを確かめて満たさなければ拒否する。fde の gate（`crates/fde/src/remote_gate.rs`）は**補助**として残す
（主たる防御ではない。§7 の「ゲートの実体は local」とも矛盾しない: 判定は検証コード＋OS 権限で、外部サービスは何も増えない）。

### 14.2 置き場所

置き場所は **OS ごとの定数**とする（決定 D、ref `rootstore-path`、2026-12-23）: macOS は `/private/etc/harness/remote/`、Linux は `/etc/harness/remote/`。
macOS の `/etc` は `/private/etc` への symlink なので、14.3 の「symlink でない」を保ったまま辿れるよう実パスを定数にした（symlink の許可リストは持たない）。
以下の表の `/etc/harness/remote/` はこの定数を指す。

| ファイル | 置き場 | 理由 |
|---|---|---|
| `trusted-keys` | `/etc/harness/remote/` | 受理の根拠。書き換えられると偽の回答が通る |
| `revoked-keys` | `/etc/harness/remote/` | 失効の根拠。消されると失効した鍵が復活する |
| `machine-id` | `/etc/harness/remote/` | 回答の宛先束縛。書き換えられると他マシン宛の回答が通る |
| `nonces` | `<アカウントホーム>/.harness/remote/`（従来どおり） | 毎回の適用で書くのでユーザー書き込みが要る |

`machine-key`（relay 認証用の秘密鍵）も従来どおりユーザー領域に残る（§4.2。これは回答の受理根拠ではない）。

**残余リスク（nonce をユーザー領域に残すこと）**: model が `nonces` を消せば、**既に人間が署名した回答**の replay が再び可能になる。
ただしその回答は `target-machine`・fp・`expires_at` で束縛されたままで、replay で成立するのは「人間が一度承認した同じ回答の再適用」だけ。
被害は期限内に限られ、新しい承認の偽造にはならない（偽造には信頼鍵が要り、それは root 所有）。測っていない: 期限内 replay が実害になる Ask クラスの列挙。

### 14.3 検証側の規則（拒否が既定）

`verify_answer`（および `backlog remote list` が読む経路）は、署名・payload を見る**前に**ストアを検査する。次をすべて満たさない限り Err（拒否）:

1. `trusted-keys`（必須）、存在する `revoked-keys` と `machine-id` の各ファイル（`machine-id` が無いことの扱いは従来どおり `MachineCheck` が決める）、およびそこへ至る **`/` から各ファイルまでの全ディレクトリ**が
   - uid 0 の所有であること、
   - group / world 書き込み不可であること（`mode & 0o022 == 0`）、
   - symlink でないこと（`lstat` で見る。ファイルもディレクトリも）、
   - ファイルは通常ファイル、ディレクトリはディレクトリであること。
2. `stat`/`lstat` が失敗した（不在・権限・IO）場合は拒否。`trusted-keys` の不在も拒否（空の信頼 = 受理ゼロではなく、判定不能として扱う）。
   `revoked-keys` の不在のみ「失効なし」を意味する（既存規則 R3 のまま。root 所有のディレクトリ内の不在はユーザーが作れない）。
3. 拒否メッセージは、人間がそのまま実行できる**具体的な sudo コマンド**を含む（例: `sudo chown root /etc/harness/remote/trusted-keys`、
   `sudo chmod 0644 /etc/harness/remote/trusted-keys`、`sudo chmod 0755 /etc/harness/remote`）。違反したパスごとに 1 組。

**`ssh-keygen`（H8）**: 検証が起動する `ssh-keygen`（`SSH_KEYGEN_CANDIDATES` の最初の通常ファイル）自身も、uid 0 所有・group/world 書き込み不可・symlink でない
ことを `lstat` で確認し、満たさなければ起動せず拒否する。署名検証の判定が「model が差し替えられるバイナリの終了ステータス」に依存してはならないため。
**候補の親ディレクトリ鎖（R9 I8）**: 候補ファイル自身に加え、アンカー（`trust_store_check` と同じ。本番は `/`、feature 下は `HARNESS_TEST_TRUST_ANCHOR`。アンカー自身は検査対象外）
から候補の親までの全ディレクトリを、信頼ストアと同じ共有ヘルパ（`walk_dir_chain`）で検査する: `lstat` で symlink でない実ディレクトリ・uid 0（seam 下は seam uid も）所有・
group/world 書き込み不可。sticky bit は免責にならない（`/tmp` 型の 1777 も拒否）。違反は `sudo chown root <dir> && sudo chmod go-w <dir>` を名指しして拒否し、
`ssh_keygen_path` はその候補を飛ばして次へ進み、全候補が落ちれば拒否する。候補がアンカーの外にあるときは `/` から鎖を検査する（検査を省かない）。
macOS では Homebrew の `/opt/homebrew/bin`（ユーザー所有）は拒否され、`/usr/bin/ssh-keygen` が使われる。

### 14.4 enroll / revoke

- `sudo backlog remote enroll …` / `sudo backlog remote revoke …` が `/etc/harness/remote/` へ**原子的に**（同一ディレクトリの一時ファイル → rename）書く。
  ファイルは mode `0644`、ディレクトリは `0755`（無ければ作る）。所有は root。
- root（実効 uid 0）でなければ、何も書かずに拒否する。メッセージは「`sudo backlog remote enroll …` で実行せよ」と実行すべきコマンドを示す。
- `backlog remote list` は読み取りだけなので root は要らない（検証側の規則 14.3 は適用される）。
- `--storage presence-required` の attestation など R3 の他の規則は変えない。

### 14.5 gate の位置づけ

`crates/fde/src/remote_gate.rs` は補助として残す: model が `backlog remote enroll` を直接叩く試みを早期に止め、人間に見える形で拒否する。
gate をすり抜ける書き込みがあっても、OS 権限がそれを実際に失敗させる。逆に gate が通したことは何も保証しない（§0 の自己申告禁止と同じ）。

### 14.6 テスト用 seam（feature `test-grant-dir` のときだけ有効。本番ビルドには存在しない）

テストは root 所有の `/etc` を作れないため、次の環境変数だけが効く（feature 無しのビルドでは読まれない）:

- `HARNESS_TEST_TRUST_DIR`: ストアの置き場（`remote_dir` の代わりに使う。空なら無視）。
- `HARNESS_TEST_TRUST_OWNER_UID`: 「root」として扱う uid。所有者の期待値と、enroll の「root か」の判定（実効 uid との比較）の両方に使う。
- `HARNESS_TEST_TRUST_ANCHOR`: 「`/`」の代わりに検査を始めるディレクトリ。**アンカー自体は検査せず**、アンカー配下の各ディレクトリとファイルを検査する
  （テスト用の一時ディレクトリは `/` から見ると root 所有ではないため）。アンカーがストアの祖先でなければ拒否。
- `HARNESS_TEST_SSH_KEYGEN`: `ssh-keygen` の候補リストの代わりに使う単一パス。この seam を使うときだけ、`ssh-keygen` の所有者の期待値が
  `HARNESS_TEST_TRUST_OWNER_UID` になる（seam なしの `ssh-keygen` は常に uid 0 を期待する）。

公開 API（テストが固定する名前。実装は同じ名前で足す）:
`harness_core::remote_sig::trust_store_check(dir: &Path) -> anyhow::Result<()>`（14.3 の 1・2。seam 有効時はアンカー基準）、
`harness_core::remote_sig::ssh_keygen_check(path: &Path) -> anyhow::Result<()>`（14.3 の ssh-keygen）。
`verify_answer` は先頭で `trust_store_check(remote)` を呼ぶ。`ssh_keygen_path()` は選んだ候補に `ssh_keygen_check` をかけて Err を返す。

### 14.7 未測定

- `/etc` → `/private/etc` の symlink: **解決済み（決定 D）**。置き場所を macOS では実パス `/private/etc/harness/remote` の定数にしたので、
  symlink の許可は不要。残る未測定: 実機の macOS で `/private`・`/private/etc` が root 所有・非 group/world 書き込み・非 symlink であること
  （標準ではそうなる見込みだが、実装者は実機で root 書き込みの通し検証をしていない。テストは seam 下の一時ディレクトリのみ）。
- `ssh-keygen` の所有者 seam: テストが `HARNESS_TEST_SSH_KEYGEN` を設定せずに `ssh_keygen_check` を呼ぶため、実装は
  `HARNESS_TEST_TRUST_OWNER_UID` が設定されているとき `ssh-keygen` の所有者として uid 0 と seam uid の両方を許す
  （seam なしの本番は uid 0 のみ）。14.6 の「`HARNESS_TEST_SSH_KEYGEN` を使うときだけ」より広い。
- （解決済み）`ssh-keygen` の親ディレクトリ鎖の検査は §14.3 の通り実装済み。残る未測定: 実機の `/usr`・`/usr/bin` 以外の候補（`/usr/local/bin` 等）の実所有者。
- 期限内 replay が実害になる Ask クラス。
