---
name: fde
description: Forward Deployed Engineer ワークフロー。外部の target リポジトリを読んで仕様を推定し(証拠は逐語引用)、既定では批准も AI が委任批准(敵対的検証つき)で行い、人間が `ratify = "human"` と書いた target だけ人間の批准を AskUserQuestion で得てから、要件ごとに RED→fix→GREEN を証跡付きで回し、未解決・未計測を逐語で報告する。委任した target は `fde report` が 0 になれば完了で、止まらずに merge・push・納品へ進み、人間は完了レビュー entry を事後にレビューする。批准前の target 変更は fde gate(PreToolUse)が拒否する。判定は `fde evidence verify`(全要件 RED→GREEN(回帰ガードは PASS でも可) で 0。PASS のみは未完了)と `fde report`(批准済みかつ全要件 RED→GREEN(回帰ガードは PASS でも可) のときだけ 0)の終了コード。
argument-hint: '[status] [target-dir]'
allowed-tools: Task, Bash, Read, Write, Edit, Grep, Glob, AskUserQuestion
---

# /fde — Forward Deployed Engineer

```
/fde [target-dir]
```

外部の target リポジトリに入り、**仕様を推定 → 批准(既定は人間、人間が委任した target は (b2) の委任批准)→ 要件ごとに RED → fix → GREEN → 報告**を回す。
判断(読解・仕様推定・テスト記述・実装)はこの skill と委譲先 agent、決定論(target 解決・批准の記録・
批准前変更の拒否・証跡の判定)は `fde` バイナリが担う。終了コードの全表は `crates/fde/README.ja.md` を参照。
対象プラットフォームは Unix 系(WSL 含む)。Windows は対象外。

## target の決め方

- `target-dir` は省略可。**ユーザーの引数をそのまま(省略ならそのまま省略して)現在の cwd から**
  各 `fde` サブコマンドの `[TARGET]` に渡す。自分でパスを組み立て直さない。
- 省略時の target は「呼び出し cwd を含む git top-level」(`fde resolve` が上へ辿って決める)。
  相対パスは呼び出し cwd 基準で解決される。git work tree の外・判定不能なら `fde resolve` は exit 2 で拒否する。
- 最初に `fde resolve [TARGET]` を実行し、出力 JSON の `root` と `state_key` を控える。exit 2 なら止めて人間に聞く。
- 状態と証跡は解決済み root で key 付けされる(同じ repo のどの下位ディレクトリから呼んでも同じ key)。
  置き場は state dir = 環境変数 `FDE_STATE_DIR`(未設定・空なら `~/.fde`)。target の中には書かない。
- ただし引数が 1 つも無い `/fde` は、この単一 target のフローではなく、下の「引数なしの `/fde`」の節に従う。

## 引数なしの `/fde` — loop と同じ順番で処理する

引数が 1 つも無い `/fde`(`status` も target-dir も無い)では、課題を `AskUserQuestion` で聞かない。
会話で課題を述べた後でも同じ(単一の課題は `/fde:loop <課題文>` か `/fde <target-dir>` で扱う)。
`crates/fde/skills/loop/SKILL.md` を最後まで Read し、その「引数が無い」場合と同じく Step 1 以降の通常ループを行う
(前提と許可・Step 0.5 も同じ)。課題の取り出しは `backlog next --claim` で、順番は p0 → p1 → wants-list → p2。
引数なしの `/fde` は loop の明示的な起動に当たる(`fde prompt-submit` も `/fde:loop` と同じく bypassPermissions を要求する)。
停止はユーザーの「止めて」(明示的な停止の指示)で行い、指示を受けたら新しい課題を claim せず loop SKILL の Step 4 を行う
(`fde stop-gate` もこの指示で停止を許す)。

## `/fde status` — 状態確認と、未登録なら許諾を得て登録へ

```
/fde status [target-dir]
```

引数の先頭が `status` のときは、その後ろの引数(省略可)を `[TARGET]` として扱う(`status` という名前の
ディレクトリとは解釈しない。省略時の target は上と同じく現在の project = cwd の git top-level)。

1. `fde status [TARGET]` を実行し、終了コードと stderr を逐語で報告する。
   - exit 0(批准済み): 続けて `fde report [TARGET]` で進捗を示す。
   - exit 2(判定不能): 止めて人間に聞く。
   - exit 1 で stderr が `gone`: 下の「復旧」に従う。
   - exit 1 で登録済み・未批准(spec 変更・失効を含む): (b) / (b2) の批准手順へ戻るかを聞く。
2. **exit 1 で stderr が `is not registered`(まだ何も登録していない)なら、そこで止めずに
   `AskUserQuestion` で登録へ進む許諾を得る。** 質問には次を必ず載せる:
   - 解決した target root(`fde resolve` の `root`)
   - 登録は (a) の仕様推定 → `fde begin` であり、**登録した瞬間から批准まで fde gate が target への編集と、
     target 内・target を名指す Bash を拒否する**こと。さらに未批准 target がある間は、どの repo でも
     解決できない語(`$`・グロブ・`{` 等)を含む Bash が拒否されること(並行セッションにも効く)
   - spec に書く課題(何を直すか)。ユーザーの指示から特定できなければ、選択肢に「課題を指定する」を含める
   選択肢は「登録へ進む(課題: …)」「target を変える」「登録しない」を基本とする。
3. 許諾が得られたら、通常の (a) 把握 → `fde begin` → (b) 批准へ進む。
   **許諾で拒否された(登録しないを選んだ・許諾が無い)ら、何もしない**: `fde status` の結果を伝えて終わる。
   `fde begin` を自分の判断で実行しない。spec の下書き・backlog 起票・代替案の提示もしない。
4. 未登録の検出は `fde status` の stderr による。state dir(`~/.fde/targets/`)を Bash で直接覗かない
   (gate が拒否する)。

## Ask の出し方(hook が判定する。autonomy-enforce-1)

- **推奨がはっきりしていれば聞かずに選び**、`fde decide --question <Q> --chosen <C> --alternatives <A>... --why <W>` で記録する
  (interventions の D レコード。記録できなければ exit 2 で、必要なものが stderr に出る)。
- **僅差・人間の判断が要るもの**は、質問文に `[close-call: 理由]` を付ける内容として
  `fde pending add --question <Q> --need <必要なもの> [--options <O>...]` に積み、区切りでまとめて聞く(1 回 4 問まで)。
  回答は `fde pending resolve <id> --answer <A>`。一覧は `fde pending list`(今いる repo の項目だけ。repo 未記録の旧項目はどこでも出る。resolve は id 指定でどこからでも可)。
- **不可能なら**、何をしてほしいか・何があればできるかを `--need` に書いて止まる(`--need` が空の項目は積めない)。
  他の判定がすべて allow で background task が無い stop では、`fde stop-gate` が未解決の一覧を出して 1 回 block する
  (同じ一覧では 2 回止めない。pending が読めないときは止めずに `systemMessage` で言う)。
- **push の許可は聞かない**: 委任経路(`push.toml` の `remotes` にあり `push-human.toml` が無い)の `[push-grant …]` Ask は
  ask-gate が拒否する。`fde push-grant --delegated` を使う。
- **戻せない操作**は `[irreversible: <delete|production|payment|external-send|customer-submission>]` を付けて聞く。
- `fde ask-gate`(PreToolUse、`AskUserQuestion`)は、ラベルが `(Recommended)` で終わる選択肢を持つ質問に
  `[close-call: 理由]` も `[irreversible: …]` も無ければ拒否する。`[fde-ratify `・`[fde-forget `・`[fde-handover ` を含む質問は対象外。
  宣言の真偽は検査しない。判定できない payload（JSON でない・questions が無い）と ask-gate 自身の panic は deny（判定不能は制限側）。
- **規則を memory に置かない**: `fde memory-gate`(PreToolUse、`Write|Edit|MultiEdit`)は、memory ディレクトリの
  `type: feedback` や `type` の無いメモの書き込みを拒否する。コードにする(`fde pending add` か backlog)。
  Bash 経由の memory への書き込みは判定しない(既知の抜け)。

## 顧客への質問リスト(`fde questions`)

曖昧点は推測で埋めず、spec の `[[assumption]]` に書く(任意で `evidence_quote` = 顧客文書の逐語引用)。
`fde questions [TARGET] --out DIR`(DIR は既存のディレクトリ。批准前でも可)が `DIR/questions.md` を書く:
`blocking = true` は番号付き質問(依存する要件 id・原文・`回答: ＿＿＿`)、それ以外は「前提として置いたもの(確認のみ)」。
exit 0 = 質問なし / 1 = blocking の質問あり(ファイルは書く。顧客に送って回答を待つ) / 2 = 判定不能(何も書かない)。
`fde deliver` も同じ形式の `questions.md` を納品物に含める。
批准前(target が Unratified)でも、モデルは Bash で `fde questions [TARGET] --out DIR`(`--out=DIR` も可)を実行してよい。
ただし DIR は **target・fde の state dir・`~/.fde` の外**に解決されること(cwd 基準で解決し symlink・`..` を辿った後に比較。
未作成なら最寄りの既存の祖先で解決)。`--out` なし・target 内・解決不能は gate が拒否する(unratified な target には何も書かない)。
連結・パイプ・リダイレクト・`$(...)` を含む形は `fde report` と同様に許可されない。

## 不変条件(外さない)

1. **批准前に target を変更しない。** `fde gate`(PreToolUse hook、matcher `Bash|Edit|Write|MultiEdit|NotebookEdit`)が、
   `fde begin` 済みで未批准の target への編集を拒否する。判定不能も拒否。拒否されたら**別経路で同じことをしない**
   (相対パスで target を名指す・別ディレクトリから回り込む等は禁止)。拒否理由を逐語で人間に返す。
2. **批准は既定で委任される(裁定 S6・S7)。人間への確認待ちは廃止した。人間は結果を事後にレビューする。** `target.toml` が無い、または `ratify` キーが無い target は
   `delegated-reversible` とみなす。その場合のモデルの出口は `fde ratify --delegated --verdict <FILE>` だけ(下の「(b2) 委任批准」。
   条件は S4 のまま: linked worktree・別の検証者・未解決の指摘なし・blocking な仮定なし)。人間専用になるのは `ratify = "human"` と
   書いた target と、`target.toml` が**読めない・壊れている・値が不正**な target(「無い」と「読めない」は別。判定不能は制限側)。
   人間専用の target では自分で答えない(自律モード・`condukt policy answer` でも escalate 扱い)。
   `target.toml` と state dir へのモデルの書き込みは gate が拒否する。
   **委任した target は `fde report` が exit 0 で完了**で、そこから merge・push・納品まで人間を待たずに進む(下の「(f) 完了後の流れ」)。
   人間は事後に overwatch のレビュー窓口(`overwatch review-queue`)の完了レビュー entry を見て、修正・意見を入れる。
   途中の相談・不明点・判定不能を AskUserQuestion で聞くのは禁止ではない(聞いてよい)。
3. **exit 2 は常に「判定不能」**(gate では deny)。pass 扱いにしない。止めて人間に聞く。
4. **完了の判定は終了コードで行う。** `fde evidence verify`(0 = 全要件が RED→GREEN。unresolved・unmeasured・
   PASS のみは 1。2026-11-04 のユーザー裁定: PASS のみの要件は完了ではない)と `fde report`(0 = 批准済みかつ全要件が
   RED→GREEN。未批准・unresolved・unmeasured・PASS のみは 1)。両者の違いは未批准の扱いだけ(verify は 2、report は 1)。
   「全要件を RED→GREEN で検証した」と言えるのはこれらが exit 0 のときだけ。
   **回帰ベースライン(任意)**: `fde baseline --cmd '<CMD>' [TARGET]` で、批准済み target の ratified HEAD・clean な状態で CMD(例: `cargo test --workspace`。libtest 出力に `test <name> ... ok` と `test result:` 行が出るもの。TAP 形式の `ok N - name` / `not ok N - name` も読む。`not ok` と `# SKIP` / `# TODO` 付きの行、同名の `not ok` がある名前は通過に入れない)を実行し、合格テスト名を記録する。以後 `fde report` は CMD を再実行し、記録時 ok だったテストが今 ok でなければ「回帰ベースライン: 退行」として列挙して exit 非 0 にする(未設定なら「回帰ベースライン: 未設定」で従来どおり)。再実行できない・解析できない・stale のときは判定不能(exit 2)。未批准 target では拒否される。CMD の中身の正しさ(偽の合格行)は検出されないので、report に出る CMD を事後に確認する。
5. テストを書く agent と実装する agent は別にする。
6. **target の HEAD は批准時のコミットから前進させるだけ。** 批准は target の HEAD コミット(と dirty かどうか)を記録し、
   各証跡も CMD 実行直前の HEAD / dirty を記録する。批准後に target root で `git reset`・ブランチ切り替え・履歴の
   書き換えをすると、記録は「批准した履歴の上」に無くなり、`fde evidence red|green|pass|verify` と `fde report` は
   exit 2 になる。そうなったら止めて人間に聞く。人間が現在の HEAD で再批准(`fde ratify`)すると新しい証跡 epoch に
   なり、以前の記録は残るが無視される(`fde report` の `ignored:` 行に件数が出る)ので、全要件の RED / GREEN / PASS を
   記録し直す。**同じバイトの spec** を前進したコミットで再批准した場合も以前の証跡は判定から外れる(2026-11-04 のユーザー裁定で現状維持)。
   **例外(A3。人間の裁定 「失敗の記録だけ引き継ぐ」)**: spec のバイトが変わった再批准で、変わった要件が 1 つ以上あり、かつ変わっていない要件がある
   とき(全要件の指紋が同じなら何も引き継がれない)、変わっていない要件の **RED だけ**が新しい epoch に引き継がれる(記録の HEAD が旧批准 HEAD から新批准 HEAD までの間にあるものだけ)。
   その要件の GREEN は引き継がれない: 同じ CMD の GREEN を新しい epoch の現在のコードで取り直す(RED は要らない)。変わった・
   追加された要件は RED → GREEN をやり直す。要件が変わったかは、要件ごとの fingerprint(要件の表全体と、その要件が依存する
   `assumptions` の表の SHA-256)の比較で決まり、判定できなければ変わったとみなす。コメント・空行・順序だけの変更は
   要件が変わらないので、同じ spec の再批准(全記録が外れる)と同じ扱いになる。`fde ratify` が要件ごとの分類を出力し、
   `fde report` / `deliver` は引き継いだ記録に印を付ける。再批准後は新しい spec fingerprint になるので、完了レビュー entry も新しい fingerprint で 1 回記録し直される。
   同じ HEAD での再批准なら記録は数えられ続ける。旧版の fde が書いた `ratified_head` の無い記録が残っている場合は
   再批准しても 2 のままなので、人間に聞く。
   修正はコミットとして積む(merge / fast-forward / 新規コミット)。ただしコミットは **CMD の外**で行う:
   `fde evidence red|green|pass` は CMD の前後で HEAD を観測し、CMD の実行中に HEAD が変わる(後退・前進〈コミット〉・
   観測不能)と終了ステータスに関わらず exit 2 で何も記録しない(後退は 2026-11-04、前進・観測不能は 2026-11-05 のユーザー裁定。前進も拒否するのは、
   記録の HEAD が結果の属する tree を表さなくなり、CMD が自分で修正をコミットして来歴規則を満たせてしまうため)。
   比較は CMD の前後 2 点だけなので、途中で HEAD を動かして元に戻す CMD は検出されない。そういう CMD を使わない。

## 並列実行の規則(fde-parallel)

並列に実行できる資源と作業があるときは、実行する。互いに依存しない要件を習慣で 1 件ずつ逐次に回すのは、安全な既定ではなく
run の欠陥である(「そのほうが簡単」「今までそうしてきた」は理由にならない)。逐次にしてよい理由は次の 3 つだけ:
(1) parallelguard が呼び出しを拒否した(マシンが高負荷。推測ではなく guard の答えに従う)、
(2) condukt の衝突解析が、計画されたファイルの重なりを示した(重なる要件は別の worktree で並行させるか、直列にする)、
(3) その要件が他の要件の結果を必要としている。

どの要件が今すぐ並列にできるかは `fde run next` の `parallel` が示す(`parallel.red` = RED を取れる要件、`parallel.green` = GREEN を取れる要件)。
`phase` は見出し(最小の phase)にすぎず、`phase` だけを見て 1 件ずつ進めない。fde は要件間の依存を知らない:
依存のある要件を同じバッチに入れるかどうかは、spec を読んだあなたが決める。fde は agent を起動しない。起動するのはあなた。
`fde evidence` の台帳と `fde run classify` の連続失敗の記録は排他ロックで守られているので、複数の記録を同時に走らせてよい。

<!-- fde-skill-ref: references/a-understand.md -->
**(a) 把握 — 仕様を推定する** の本文は `references/a-understand.md` に移した(逐語・無改変。見出しもそのファイル内)。(a) 把握に入るとき(仕様の推定・ingest・逐語引用の作り方) は、先にそのファイルを最後まで Read してから進めること(要約で済ませない)。

## (b) 批准 — 人間に確認する

1. 推定 spec の要件ごとに `statement`・`acceptance`・根拠の逐語引用(`file:line`)を並べ、
   `AskUserQuestion` で「この仕様で批准するか / どこを直すか」を聞く。**自分で答えない。**
2. 人間が修正を求めたら spec を直し、もう一度聞く。spec ファイルを 1 バイトでも変えると批准は外れる
   (fingerprint = 内容の SHA-256)。批准後に直した場合も同じく再確認が要る。
3. **批准は Ask だけで、項目ごとに成立させる**(2026-12-11 ユーザー裁定「Askだけで十分」「批准の項目はそれぞれ Ask にする」。
   人間に `! fde ratify` を打たせない)。
   - spec の `[[requirement]]` と `[[assumption]]` の**各 id を 1 問ずつ** `AskUserQuestion` で聞く(1 回の呼び出しに 4 問まで。
     項目が多ければ複数回に分ける)。各質問文に marker `[fde-ratify <state_key> <fingerprint> <item-id>]` を含め
     (`state_key` は `fde resolve` の値、`fingerprint` は登録した spec ファイル内容の SHA-256 小文字 hex。`sha256sum <spec>` の
     先頭 64 桁)、その項目の statement・acceptance・根拠(仮定なら statement・basis・reversible)を本文に書き、
     承認の選択肢のラベルを**ちょうど `批准する`** にする。
   - 人間が `批准する` を選んだ項目だけを PostToolUse hook(`fde ask-record`)が state dir に記録し、同じ spec・同じ登録の
     承認に追加していく。自由記述・他のラベル・item の無い旧 marker・モデルが `answers` を事前記入した呼び出しは承認にならない。
     「直してほしい」と言われた項目は spec を直す(spec が変わると fingerprint が変わり、全項目を聞き直す)。
   - 全項目がそろったら `fde ratify --by-ask [TARGET]`(**ちょうど 1 回の単独呼び出し**)を自分で実行する。欠けている項目が
     あれば exit 1 で、stderr に未承認の item id が並ぶので、その項目を Ask する。承認は批准時に消費され、`fde begin` を
     やり直した後や spec を変えた後の古い承認は使えない。
   - `fde ask-record` を Bash から呼ばない(gate が拒否する。hook 専用)。`--by-ask` の無い `fde ratify` は人間専用のまま。
   - 未検証: hook payload の回答が人間の回答だけから来ることはテストしていない(Claude Code 本体の挙動。`src/ask.rs` 冒頭)。
   (この 1〜3 の人間の批准を使うのは、`target.toml` が `ratify = "human"`(または読めない・不正)の target だけ。
   それ以外は既定で委任なので、この 1〜3 の代わりに下の「(b2) 委任批准」を使う。)
4. 先へ進む条件は `fde status [TARGET]` が **exit 0**。1(未批准・spec 変更あり)なら (b) に戻る。
   2 は止めて人間に聞く。
5. `fde ratify` は target に**コミットが 1 つ以上ある**ことを要する(HEAD を記録するため。コミットの無い repo では
   exit 2 で何も記録しない)。旧版の fde で批准した target(HEAD 記録なし)は `fde status` では批准済みのままだが、
   evidence / verify / report が exit 2 で再批准を求める。そのときは人間に再批准(`fde ratify`)を依頼する。

<!-- fde-skill-ref: references/b2-delegated-ratify.md -->
**(b2) 委任批准** の本文は `references/b2-delegated-ratify.md` に移した(逐語・無改変。見出しもそのファイル内)。(b2) 委任批准を行うとき、または target.toml の `[sandbox]` / `[env]` を触るとき は、先にそのファイルを最後まで Read してから進めること(要約で済ませない)。

**webqa が無い環境の web 要件**(`command -v webqa` が失敗する。backlog a507efeb):
- 代替 CMD の標準形は、exit code で判定する 1 本のスクリプト(`node <script>` / `python3 <script>`)。exit 0 = clean / 1 = violation / 2 = 判定不能(入力が読めない・前提の道具が無い)で、`webqa` と同じ意味にそろえる。
  静的成果物・リンクはファイルの存在と HTML の参照先の解決を検査する。HTTP の応答は `curl -fsS -o /dev/null -w '%{http_code}' <url>` の結果を期待値と比べる。`curl` の非 0 終了は判定不能(exit 2)として扱い、合格にしない。
- 描画を実測する要件(幅 360px での `scrollWidth` など、headless browser が要るもの)は、ブラウザが無ければ GREEN を取らない。静的検査に縮めて GREEN にしない・PASS で代用しない・要件を消さない。
  証跡を付けないまま残すと `fde report` の `unmeasured (no evidence)` に載り、target は未完了(`fde report` 非 0)のまま止まる。それが正しい結果である。
  報告には **未計測** と逐語で書く(「未計測: R3 — headless browser が無いので 360px の `scrollWidth` を測れない」)。別マシンで測れるなら `references/env-tests.md` の export / import で合算する。

<!-- fde-skill-ref: references/c-d-red-fix.md -->
**(c) RED と (d) fix** の本文は `references/c-d-red-fix.md` に移した(逐語・無改変。見出しもそのファイル内)。(c) RED を書くとき、(d) fix を委譲するとき、失敗の分類(`fde run next` / `fde run classify`)・停滞検出(`fde run stall`)が要るとき は、先にそのファイルを最後まで Read してから進めること(要約で済ませない)。

<!-- fde-skill-ref: references/env-tests.md -->
**環境依存のテスト** の本文は `references/env-tests.md` に移した(逐語・無改変。見出しもそのファイル内)。アプリを作る target で環境依存のテストを扱うとき、別マシンの証跡を合算する(`fde evidence export` / `import`)とき は、先にそのファイルを最後まで Read してから進めること(要約で済ませない)。

## (e) 報告

1. **判定**: `fde evidence verify [TARGET]` — 0 = 全要件が RED→GREEN / 1 = 欠けあり(unresolved・unmeasured・
   PASS のみの要件を stderr に列挙)/ 2 = 判定不能。完了と言えるのは exit 0 のときだけ。
2. **一覧**: `fde report [TARGET]`(批准時 HEAD と clean/dirty、現在の HEAD、要件ごとの状態と各記録の HEAD・clean/dirty、
   unresolved / unmeasured の節)。
   一覧は未批准の target でも出る(`ratification: UNRATIFIED` / `evidence: not evaluated`)が、そのときの終了コードは 1。
   exit 0 は批准済みかつ全要件が RED→GREEN のときだけ。未批准(未登録・未批准・批准後の spec 変更)や、unresolved・
   unmeasured・PASS のみの要件があれば exit 1 で理由を stderr に出す(verify と同じく PASS のみは完了に数えない。
   違いは未批准の扱いだけ)。2 = 判定不能。
3. 最終報告には次を**逐語で**載せる:
   - unresolved(RED はあるが GREEN が無い)要件
   - unmeasured(証跡なし)要件
   - PASS のみ(RED→GREEN を経ていない)要件
   - `fde evidence verify` と `fde report` の終了コードと stderr
   - `dirty` と表示された記録があれば、その要件と HEAD(コミットから再現できない証跡であること)
   - やっていないこと・確かめていないこと(例: 実行しなかった検査、gate に止められて進めなかった手順)

## 実行の終わり方(委任のモデル)

途中は問わずに進め、**最後に人間が確認し、修正を入れる**。fde の 1 回の実行は **`fde report` で終わる**。report には仮定・
批准の根拠・敵対的検証の指摘・未解決事項をまとめて載せる(上の (b2))。人間は最後にその report を **1 か所で確認**し、
修正する。修正は O レコード(上書き)として記録し、次の判断(仮定の置き方・批准の判断)の入力にする。
途中で人間に Ask するのは例外であり、常に行う手順ではない(相談・不明点・判定不能は聞いてよい。禁止ではない)。

## (f) 完了後の流れ — 事後レビュー(委任した target は人間を待たず、結果を人間が後でレビューする。裁定 S7)

委任した target は **`fde report` が exit 0 になった時点で完了**。人間の最終確認(「同意する」)は廃止した。
`fde report` は `事後レビュー: 人間のレビュー待ち (ブロックしない)` の行を出すだけで、何も止めない。人間が `ratify = "human"` と
書いた target にはこの流れの対象外(人間の批准が最後まで要る)。

1. `fde report [TARGET]` が exit 0 であることを確かめる(0 でなければ完了ではない。止めて報告するのではなく、不足を RED → fix → GREEN で
   埋める)。report の要件ごとの記録に `GREEN at ... (dirty)` が無いかも確かめる(RED を記録した CMD の**最後**の GREEN が dirty なら
   `fde deliver` が拒否する)。あれば先にコミットして、同じ CMD の GREEN を clean な tree で取り直す。
2. `fde deliver [TARGET] --out DIR`(DIR は target と fde の state dir の外の既存のディレクトリ)を実行する。`test-spec.md`・
   `test-report.md`・`traceability.csv`・`questions.md`(置いた前提と根拠。`fde questions` と同じ形式)の 4 点が書かれ、stdout にその 4 パスが出る。要件ごとの fingerprint(ratification.json の記録値、全 64 桁)は traceability.csv の `要件fingerprint` 列と test-spec.md の各要件節に載る(読めなければ deliver は拒否)。`fde report` が 0 になった最初の時点(または委任 push-grant の時点)
   で、**完了レビュー entry**(`overwatch record-finding`、source `fde-deliver`、finding-id = spec fingerprint。仮定・検証者の指摘・
   未解決/判定不能の項目・根拠を載せる)が 1 つだけ記録される。記録に失敗すると deliver / push-grant は exit 2 で何も書かない。
   exit 1(dirty な GREEN・dirty な作業ツリー・衝突)・exit 2(判定不能)では何も書かれない。**書かれた文書は納品前に人が読む**
   (伏せ字は既知の形式だけで、完全ではない)。`fde status` は記録済みの entry id を出し、`fde run next` は完了した委任 target に `deliver` を返す。
   deliver は target の `docs/specs/fde/<spec-id>/` にも `spec.toml`・`traceability.csv`(委任批准なら `verdict.json` も)を書くので、
   `test-report.md` には「回帰ベースライン」節があり、記録があり退行なしなら `退行なし`・ベースラインの CMD・批准時のコミットと spec fingerprint を、記録が無ければ `未設定` と明示する(退行・stale・判定不能なら deliver は書かずに拒否する)。
   deliver 後にそれを commit して merge する(fde は commit しない。順序は deliver → commit → merge → push-grant → push → forget)。
   そこに内容の違う既存ファイルがあると exit 1 で何も書かない。
3. **聞かずに**、2. の納品記録を commit してから merge し、`fde push-grant --delegated --verdict <FILE> <remote-url> <ref> <sha>` で push の許可を AI が決めて取り(人間の
   Ask 画面は出さない)、push する。人間の同意を待たない。push-grant の前提(verdict ファイル・push.toml の許可・検証者の分離)は
   push-grant の docs を読む。**検証者の identity は自己申告(self-declared)であり、fde は本人確認しない**。push してよい remote は
   `<pw_dir>/.fde/push.toml` に書く: `remotes = ["<remote-url>", ...]`。`push.toml` は gate の対象外で、モデルが書いてよい(2026-12-14 ユーザー裁定。
   無い・読めない・`remotes` が無い場合は委任 push-grant が拒否される)。人間が確実に止めたいときの上書きは、人間が
   `<pw_dir>/.fde/push-human.toml` に `push = "human"` と書く(モデルは書けない。`push-grants` も同様に保護)。
   push の権限そのものを問う Ask は出さない。Ask は何を作るかと作業上の不明点だけ。
4. **登録を外す `fde forget [TARGET]` は最後の手順**: `fde deliver` が納品文書を書き終え、完了レビュー entry が記録済みになってから実行する
   (deliver 前は人間の Ask `削除する` 経路のまま)。`fde deliver`・commit・merge・push がすべて終わってから実行する。

### 顧客 repo への納品経路(A7: 納品ブランチと PR)

target が顧客の repo(自分の repo の main に merge して終わりではないもの)のときは、上の 1.〜3. の代わりに次の順で納品する。
`docs/DESIGN-client-delivery.md` A7 の手順であり、fde のコマンドが強制するのは `fde report` / `fde deliver` / `fde push-grant` の各検査だけ
(ブランチ名や PR の中身を fde は検査しない。この手順を読んだ agent が守る)。

1. `fde report [TARGET]` が exit 0、`fde deliver [TARGET] --out DIR` が成功していること(上の 1.・2. と同じ。判定不能が 1 つでも残る間は納品しない)。
2. target の repo で、批准時の base commit から**納品ブランチ** `fde/deliver/<spec-id>` を切り、RED→GREEN の commit と
   `docs/specs/fde/<spec-id>/` の納品記録をそのブランチに載せる。顧客の default branch(main 等)には直接 commit も merge もしない。
3. **納品ブランチの push は external send(外部送信)なので、人間に Ask する**。`fde push-grant --delegated` は使えない
   (委任 grant が許すのは `refs/heads/main` だけで、`crates/fde/src/push_delegate.rs` の `REQUIRED_REF` がそれ以外の ref を拒否する)。
   Ask には push 先の remote・ブランチ名・sha を載せる。
   B3 の egress allow を案件の profile に書いているときは、顧客 remote のホストをそこに含めておく。blastguard が Deny するのは
   URL を明示した push(`git push https://host/...`)だけで、名前付き remote(`git push origin`)は URL を読まないので allow の外でも通る。
4. **PR の作成は customer submission(顧客への提出)なので、必ず人間に Ask する**(上の「人間に聞いて止まってよいのは次の 3 つだけ」の 3.)。
   Ask には PR の宛先 repo・base branch・納品ブランチ・PR 本文の案を載せる。PR 本文は `fde deliver` の出力(`test-spec.md`・試験成績・
   traceability)から作り、evidence id に紐づかない記述は書かない(A4 と同じ。§4)。未解決・判定不能・未計測の項目は逐語で本文に残す。
5. 人間が承認したら PR を作る(`gh pr create` 等)。作成後の URL を完了レビュー entry(`overwatch record-finding`)に追記し、
   それから `fde forget [TARGET]` で登録を外す(上の 4. と同じく最後の手順)。

### 判定不能(exit 2 / undetermined)の項目は止めずに記録し、自動で merge も push もしない

要件の記録が読めない・`fde evidence` が exit 2 になるなど、判定不能(undetermined)になった項目は、**その場では聞かない**。人間の手が要るものは
`fde pending add --need <何があればできるか>` に積んで区切りでまとめて聞く。fde はその要件を
`undetermined`(RED / GREEN / failed とは別。理由を逐語で)と記録し、`depends_on` で依存していない独立な要件は進める(`fde run next` は未完了・
判定不能の要件に依存する要件を出さない)。判定不能の項目が 1 つでもあれば run は完了ではない(`fde report` は 0 にならず、`fde deliver` は拒否する)。
**その項目の作業は自動で merge せず、自動で push もしない**(push は `fde push-grant --delegated` が、同じ repo の登録 target の
`fde report` が clean でなければ拒否する。merge を止める仕組みは fde に無く、この手順を読んだ agent が守る。完了レビュー entry にも
そう書かれる)。判定不能の理由はレビュー entry に逐語で載り、人間が事後に判断する。

### 人間に聞いて止まってよいのは次の 3 つだけ

1. **仕様の判断の Ask**: blocking な仮定、解消できない矛盾(spec-judgment)。
2. **`ratify = "human"` と書いた target**: 人間の批准を AskUserQuestion で得る。
3. **戻せない・外に出る操作の Ask**: delete(削除)、production(本番)、payment(支払い)、external send(外部送信)、customer submission(顧客への提出)。

これ以外(最終確認・merge・push の許可・判定不能の項目)ではその場で止めない。僅差・不可能・判定不能で人間が要るものは
`fde pending` に積み、区切りの stop でまとめて聞く(上の「Ask の出し方」)。

## 未批准 target・納品・後始末の細かい挙動(fde-t16)

読み取りだけの fde 呼び出し: 未批准 target があっても、`fde --version`・`fde -V`・`fde --help`・`fde -h`・`fde help` の単独呼び出し(引数はこの 1 語だけ。呼び出し名は PATH の `fde` か plugin bin の絶対パス)は gate が通す。`fde help ratify` や連結・リダイレクト・環境変数の前置は従来どおり拒否される。fde の版や使い方を確かめるのに登録や批准は要らない。

未批准 target 内の読み取り: `fde status|report|run next|resolve|evidence verify`・`ls` `cat` `head` `tail` `grep` `rg` `wc` の単独呼び出しと、それら同士だけのパイプ `|` は gate が通す(`git status|log|diff|show` は外部コマンドを実行しうるので含まない。展開・リダイレクト・連結は不可。呼び出し名は、`fde begin` が素の `fde` のみ、`fde status|report` などの上の許可リストと `fde wait` は plugin bin の絶対パスも可。詳細と限界は `references/a-understand.md`)。

未批准 target から抜ける: cwd が未批准 target の中でも、`cd <絶対パス>` の単独呼び出し(引数は 1 つ、オプション・引用符・`.`/`..` の要素なし)は、そのパスが実在するディレクトリで、解決した結果が登録済みのどの target・state dir・push-grants の中でもなければ通る(例 `cd /tmp`)。抜けたあとの cwd は target の外なので、続く呼び出しはその cwd と語で判定される。EnterWorktree はセッション全体を別の worktree に隔離する操作なので、未批准 target から抜ける手段には使わない。抜けるには `cd` を使う。`cd /tmp` で repo の外に出ても、SendMessage は session-master の gate が判定し、`main` 宛てと自セッションの subagent(agentId)宛てなら通り、それ以外は Deny される(0.1.340〜。それまでは repo の外からの SendMessage はすべて Deny だった)。

`fde deliver --out DIR` の作成: DIR が無く(symlink でもなく)親が存在するなら、場所の検査(target・state dir の外)と文書の生成が成功したあと、DIR を 1 階層だけ作って書く。親も無いときは何も作らず exit 1 で、stderr に `mkdir -p <DIR>` を示す(深い作成はしない。誤ったパスに木を作らないため)。DIR を作ったあとの書き込み失敗・衝突では、書いたファイルと、自分が作った空の DIR を消す。作成時に DIR が既にあった(競合・dangling symlink)ときは exit 1 で、その DIR には触らない。

`--tdd-task` は green 専用: `fde evidence pass` / `red` に `--tdd-task`(空文字を含む)を付けると、CMD を実行する前に exit 1 で拒否し、何も記録しない。tdd の oracle が確かめるのは GREEN だけで、PASS / RED では黙って無視せず誤用として止める。`--tdd-task` は `fde evidence green` にだけ付ける。

古い版の fde と `/reload-plugins`: 記録(evidence・registration・ratification・ask・env 状態・owner)の schema がこの fde の読める最大値より大きいと、エラーに「この fde(版 X)は記録より古い」と、rollout の直後なら `/reload-plugins` を実行する旨が付く。判定不能(exit 2 / deny / block)であることは変わらない。旧い schema・壊れた記録・空の owner には付かない。

作業の順序は「deliver → forget → worktree の削除」。worktree を先に消すと、登録した root が gone になり、forget に Ask が要る。納品(`fde deliver`)を済ませ、`fde forget` で登録を消してから、最後に worktree を削除する。

## 終了コードの読み方(要約)

- `resolve`: 0 / 2。`begin` / `ratify` / `evidence red|green|pass`: 0 記録 / 1 拒否 / 2 判定不能(`begin` の 2 は、検査が拒む spec も含む)
  (`ratify` は HEAD・dirty が判定できないとき、`evidence` は旧形式の批准、現在の HEAD が批准時 HEAD の子孫でないとき、
  CMD の実行中に HEAD が変わったときも 2)。
- `evidence verify` / `report` は、批准時 HEAD ≤ 各記録の HEAD ≤ 現在の HEAD(祖先または同一)が成り立たない・比較できないとき 2。
- `report`: 0 完了(批准済みかつ全要件 RED→GREEN(回帰ガードは PASS でも可))/ 1 未完了(未批准、または unresolved・unmeasured・PASS のみの要件あり)/ 2 判定不能。
- `deliver`: 0 納品文書 4 点(test-spec.md・test-report.md・traceability.csv・questions.md)を書いた(`report` が 0、完了レビュー entry を記録できた、最後の GREEN と作業ツリーが clean。最終確認は無い)/ 1 拒否(上のどれかが不成立・DIR が不適切・既存ファイルと衝突)/ 2 判定不能(記録が読めない・git が答えられない・`--out` 無し)。1 と 2 では何も書かない。
- `status`: 0 批准済み / 1 未批准(target が消えた〈gone〉場合も 1)/ 2 判定不能。`evidence verify`: 0 完了(全要件 RED→GREEN(回帰ガードは PASS でも可))/ 1 欠け(PASS のみを含む)/ 2 判定不能。
- `forget`(`target.toml` は人間の設定なので**消えずに残る**〈stderr に出る〉。残った `target.toml` だけのエントリは「未登録」。削除は `target.toml` 以外の状態ファイルを先に消し `registration.json` を最後に消すので、途中で失敗すると exit 2 で登録は残る〈状態ファイルの一部だけが消えていることはある。もう一度 `forget` する〉。同一プロジェクトで証跡ゼロ、または `fde deliver` の後で完了レビュー entry が記録済みのときだけ単独で可。それ以外は Ask `削除する` のあと `fde forget --by-ask`): 0 削除 / 1 未登録・承認なし(`--by-ask`)/ 2 判定不能。
- `gate`: 0 allow / 2 deny。引数エラー(clap)も 2。どれも 2 は pass ではない。

<!-- fde-skill-ref: references/recover-gone.md -->
**復旧: 登録済み target が消えた(gone)とき** の本文は `references/recover-gone.md` に移した(逐語・無改変。見出しもそのファイル内)。target が gone になった・壊れた登録で gate がすべてを拒否する・root が git repo でなくなったときは、先にそのファイルを最後まで Read してから進めること(要約で済ませない)。

## backlog タスクから始める(`fde intake` / `fde intake done`)

- `fde intake --task ID --spec <spec> [TARGET]` は backlog タスク ID を確保(`backlog next --claim --id ID`。指定 ID だけを claim し、キュー先頭の別タスクは claim しない)してから `fde begin --spec` と同じ登録をする。ID が claim できない(pending でない・他セッションの lease 中・存在しない)なら exit 1(何も確保されない)、backlog が使えない・出力が読めないなら exit 2。登録に失敗したら claim を解放する。
- intake した target への `fde begin` は原則拒否される(やり直しは `fde forget` が先)。唯一の例外: intake した本人のセッションが、未批准かつ evidence の records が 0 件の間に `fde begin --spec 新spec` を打つと spec だけが差し替わる(intake.json と owner は変わらない)。批准済み・evidence あり・別セッション・状態が読めない場合は従来どおり(読めないときは exit 2)。
- linked worktree を 1 つ以上持つ repo の primary 作業ツリーは、`fde begin` / `fde intake` の target にできない(exit 1。何も登録・claim しない)。linked worktree を作ってそれを target にする。判定不能は exit 2。
- `fde intake done [TARGET]` は `fde report` が 0 のときだけ `backlog done ID --test CMD --red-rev REV` を呼ぶ(CMD/REV は現 epoch の RED 記録)。report が 0 でない・リンクが無いなら exit 1 で backlog に触らない。`backlog done` の失敗は exit 2。

## 複数セッション(fde-multisession)

- 要件に着手する前に `fde run claim --req ID` で保持する。evidence(red/green/pass)は保持者のみが記録できる。保持者が消えて heartbeat が切れたときは `fde run claim --release --force --req ID`(所有者か session-master のみ)。
- セッション id は `CLAUDE_CODE_SESSION_ID`。無いと `fde begin` は何も登録せず失敗する。
- target の所有者は `owner.json`。`fde deliver` / `fde forget` は所有者か session-master のみ。`owner.json` の無い登録は unowned (legacy registration) で従来どおり。
- 所有者を替えるときは `fde run handover --to SESSION`(人間の承認なら `--by-ask`、質問に `[fde-handover <state_key> <session>]`、選択肢 `引き継ぐ`)。
- CMD の同時実行はセッション横断バリア(`cmd-runs`)で直列になる。push は session-master の master だけ。
- `flow-watch` は fde の `${CLAUDE_PLUGIN_ROOT}/bin/flow-watch` で配布される。flow 側のコピーは /flow が shim になるまで残る。
