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

## (a) 把握 — 仕様を推定する

1. target のコード・README・テストを Read / Grep / Glob で読む(この段階では何も変更しない)。
   あわせて `command -v hostaudit` が成功するときは `hostaudit deps scan <TARGET> --json` を実行し、
   所見を証拠として記録する(package@version・id・status)。exit 1 は所見あり: 所見を列挙し、判定できなかった項目は
   「判定不能」と明記する。`hostaudit` が PATH に無いときは「dependency CVEs: NOT CHECKED (hostaudit not on PATH)」と書く。
   exit 1 以外の非 0(例: exit 2)は「判定不能」と報告し、「脆弱性なし」とは決して書かない。
   コマンドにパイプや `2>&1` は付けず、終了ステータスは Bash ツールが報告する exit code をそのまま使う。
   **「脆弱性なし」とは決して書かない**(未検査は無傷ではない)。
2. 要件素材(markdown)を **target の外かつ state dir の外**に書く。例: `~/.local/share/fde-specs/<spec-id>/req.md`。
   (state dir `~/.fde` はモデルからの書き込みを gate が拒否する。)
   各要件の根拠には **target の `file:line` と逐語引用**を付ける。引用できない推測は推測と明記する。

   **顧客テキストから始める**(要件の出所が顧客のチケット・議事録・メールのとき):
   1. 顧客文書を **target の外かつ state dir の外**に置く(例: `~/.local/share/fde-specs/<spec-id>/ticket.txt`)。
   2. LLM が req.md を書く。各要件候補に `## ` 見出しと、顧客文書の逐語引用 `> [src: FILE:N] 逐語`
      (範囲は `FILE:N-M`、N は 1 始まり)を 1 つ以上付ける。引用できない推測は推測と明記する。
   3. LLM が questions.md を書く(顧客にそのまま送れる日本語)。`- ` で 1 質問ずつ、直下に引用元の `> [src: FILE:N] 逐語` を付ける。
      引用行は質問行の**直下**で、かつ**行頭**から書く(`>` の前にインデントや空白を置かない。行頭でない行は引用として読まれず、その質問は「引用なし」の不整合になる)。
      曖昧な点は推測で埋めず質問にする。質問が無いときは `質問なし` の 1 行だけを書く。
   4. `fde ingest check --source <顧客文書>... --req <req.md> --questions <questions.md>` を実行する。
      exit 0(`ok`)になるまで次へ進まない。exit 1 は stderr の不整合(引用が顧客文書の指定行と逐語で一致しない・
      引用の無い候補や質問)を直して再実行する。exit 2 は判定不能(読めない・書式が解析できない等)なので、
      止めてユーザーに聞く。
3. 下書き spec を **`specforge draft` だけ**で作る(specforge の他のサブコマンドは使わない —
   **`specforge ratify` / `specforge queue` は使わない**。批准は fde が持つ)。
   - 同じディレクトリに `specforge.toml` を置き、`[project] root = "."`(= そのディレクトリ)にする。
     これで spec_dir・sentinel・作業ファイルはすべてそのディレクトリに出る。`[agent]` は read-only の normalize agent にする
     (書式は `crates/specguard/specforge.example.toml`)。
   - 実行: `specforge --config <dir>/specforge.toml draft --assume --id <spec-id> --req <dir>/req.md`
     **仮定モード(`--assume`)**: 人間に聞けない箇所を止まる理由にせず、**仮定(`[[assumption]]`)として spec に明記**する
     (`statement` / `basis` / `reversible` / `blocking`)。人間の判断が無いと進めない仮定は `blocking = true` にする
     (委任批准は blocking が 1 つでも残ると拒否される)。
     `/fde:loop` から `fde intake` で登録する spec は、課題の種類の仮定(statement が `type: existing|new|legacy|web|harness`)を
     ちょうど 1 つ持つこと(`legacy` は `blocking = true`。無い・未知・複数は intake が拒否する)。
     **正規形**は statement 全体が `type: web` のように `type: <kind>` だけであること(前後の空白可。「課題の種類は type: web として扱う」のような散文は正規形ではない)。
     `type:` を含むが正規形でない仮定、正規形が複数、未知の種類があると、`fde intake` は拒否(exit 1)し、`fde begin` は判定不能(exit 2)で何も登録しない。
   - 出力: `<dir>/specs/<spec-id>.toml`(specforge Spec IR TOML: `[spec] id`、`[[requirement]]` の `id` / `statement` / `acceptance`)。
     各 `[[requirement]]` には、その要件が依存する仮定の id を `assumptions = ["A1", ...]` と**宣言する**(任意だが、省くと
     「全仮定に依存する」とみなされ、仮定を 1 つ直すだけで全要件が変更扱いになり、証跡の引き継ぎが効かない)。
   - specforge が非 0 で終わった・spec ファイルが出ない・sentinel(`.specforge-pending`)が立った場合は、
     **rigor 未達は exit 13(非 0)**。止まった理由は仮定で埋められるなら仮定として spec に書いて(blocking は
     `blocking = true`)再実行する。仮定でも埋められない(不可逆・外部仕様の確定・解消不能な矛盾)ものだけ、
     (b2) の手順 3 に従って人間に聞く。「rigor 未達は人間が埋める」という運用はしない。
   - 実証の範囲: `crates/fde/tests/spike_specforge.rs` は stub agent での `specforge draft` が target を変えないことだけを示す。
     実 LLM agent の挙動は証明していない。
4. 登録: `fde begin [TARGET] --spec <dir>/specs/<spec-id>.toml`(spec は target の**外**であること。中なら exit 1。spec の中身も登録前に検査され、TOML でない・`[spec] id` が無い・要件/assumption の id が不正または重複・
   assumption に statement/blocking が無い、のような後段が拒否する spec は exit 2 で何も登録されない)。
   これで target は「登録済み・未批准」になり、gate が target への変更を拒否し始める。
   gate が有効なとき、未批准の間は cwd が target 内の Bash も、target の root パスを文字列で含む Bash も、
   語を解決すると target(登録ディレクトリのみ。他の worktree は見ない)に入る Bash(`../proj/x`、`rm -rf proj`、symlink 経由、
   `--out=proj/x`、`~/` で HOME が target など)も拒否される(target 内のテスト・ビルド・git コマンドも含む)。
   ただし例外として、全 simple command が読み取り専用と判定されるときに限り、target を名指す Bash も通る
   (`cat` / `grep` / `ls` / `head` 等と、下の許可リストの git。環境変数前置・`/` を含むコマンド名・展開語・リダイレクトは不可)。
   git の許可リストは `log`(`--no-show-signature` が必須。`--oneline` `--graph` `--decorate` `--no-decorate` `--abbrev-commit` `--no-color` `--no-merges` `--merges` `--first-parent` `--reverse` `-n <数字>` `--` だけ)、
   `rev-parse` / `merge-base`(`--` だけ)、`rev-list`(`--no-merges` `--merges` `--first-parent` `--reverse` `-n <数字>` `--`)、`cat-file`(`-p` `-t` `-s` だけ)。
   `git status` `diff` `show` `blame` `grep`、diff 系オプション(`-p` `--stat` `--name-only` `-S` `-G` `--follow` 等)、`ls-files`、
   `--no-show-signature` なしの `log` は、`.git/config` 由来の外部コマンド実行(core.fsmonitor / diff.external / textconv /
   log.showSignature の gpg 実行)や index 更新の恐れがあるので拒否される。実 git での観測: `ls-files` が core.fsmonitor を、
   `log` が log.showSignature を起動した。
   さらに未批准の target(または消えた target)がある間は、gate が解決できない語 — `$`・バッククォート・引用符の外のグロブ
   (`*` `?` `[`)・`{`・`~user`・閉じていない引用符 — を含む Bash は、target と無関係でも拒否される
   (判定不能は deny)。変数や置換を使わず、パスを字義どおりに書くこと。拒否を別構文で回避しない。
   target を読むのは Read / Grep / Glob で行う。
   **例外**: 未批准の間でも `fde status` / `fde report` / `fde begin` / `fde run next [TARGET]` / `fde wait [TARGET] [--timeout SECS]`(批准されるまで読むだけでポーリング。exit 0 批准済み / 1 timeout / 2 判定不能)は Bash で実行してよい。ただし
   **ちょうど 1 回の単独呼び出し**に限る(`fde status [TARGET]` のように書く。`;` `&&` `||` `|` `&` 改行による連結、
   リダイレクト、`$(...)` 等の置換、引用符、環境変数の前置、`./fde` や絶対パス、`command` / `env` / `sh -c` 等の
   ラッパー、引数に `ratify` を含むものは拒否される)。**`fde ratify` は人間専用**で、未批准の間はモデルの実行を拒否する。
   **`fde forget` は証跡の有無と `fde deliver` の済み具合で出口が分かれる**(下の「復旧」)。同一プロジェクト(`fde begin` の cwd の git top-level と同じ git repo の worktree〈main checkout・兄弟 worktree を含む。git の common dir が一致すること。git が答えられなければ別プロジェクト扱い〉か target 内)で、証跡ゼロ、または `fde deliver` が納品文書を書き終え、かつ完了レビュー entry(事後レビュー)が記録済みのときは、`fde forget` / `fde forget <TARGET>` を本人が実行できる(判定不能は拒否)。deliver 後の forget は merge・push・`fde deliver` のあとの最後の手順。それ以外(証跡ありで `fde deliver` 前、別プロジェクト)からは、AskUserQuestion(質問文に `[fde-forget <state_key>]`、選択肢 `削除する`)で人間に聞き、回答が `削除する` のあと `fde forget --by-ask [TARGET]` を実行する(承認が現登録に有効なときだけ消える。人間に `!` コマンドを打たせない)。未批准・証跡ゼロの登録は 24 時間で失効し、`fde status` が `失効` と出す。
   もう 1 つの例外: **`hostaudit deps scan <TARGET> [--json]`**(読み取り専用の依存脆弱性スキャン)も、
   ちょうど 1 回の単独呼び出しに限り許可される(リダイレクト・連結・追加引数・他のサブコマンド〈`hostaudit digest` 等〉は拒否)。
   target の状態が判定不能(status が 2)のときは、この例外も適用されず拒否される。
   `fde wait` は未批准の target の批准を待つために使う(exit 0 になったら次へ進む。1 は timeout、2 は判定不能)。
   **stop-gate の advisory**: background 作業が走っている間(Stop payload の `background_tasks` が 1 件以上)の stop では、
   未完了 target があっても stop-gate は block せず systemMessage の通知だけを出す(`<state dir>/stop-advisory.jsonl` に記録、
   `fde report` が件数と最終時刻を出す)。通知は完了ではない。background 作業が終わったら `fde report` が 0 になるまで続ける。

   **ゴールまで止まらない仕組み**(2026-12-15、2026-12-16 改訂): backlog driver に登録されるのは `/fde:loop` を明示起動した
   session だけである(SessionStart による全 session の自動登録は「無限loopは論外」の裁定で撤去した)。driver の stop-gate は
   backlog の残作業で block する。また driver かどうかに関係なく、session が所有するブランチ(session worktree で checkout 中)に main へ
   未 merge の commit がある間は block する(merge すれば解ける有界な条件)。session-master の queue に pending があっても stop の理由にはならない — merge を queue に積んだ後も
   backlog の次の作業を進める。所有関係が読めないときは block せず systemMessage で名指しされる。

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

## (b2) 委任批准 — 批准は「機能」(既定。人間専用にした target を除く)

既定で使える(設計: `docs/DESIGN-fde-autonomous-run.md` 裁定 S4 と、それを置き換えた裁定 S6)。
設定は `<state_dir>/targets/<state_key>/target.toml` の `ratify`。**ファイルが無い、またはキーが無いと `delegated-reversible`**。
人間が `ratify = "human"` と書くと人間専用に戻る。ファイルが読めない(IO エラー・ディレクトリ・UTF-8 でない)・TOML として壊れている・
値が不正(未知の文字列・文字列でない)ときも人間専用で、`fde ratify --delegated` は判定不能(exit 2)で何も書かない。
モデルはこのファイルを書けない(gate が state dir への書き込みを拒否する)。
S6 で変わったのは**既定だけ**。ほかの条件(linked worktree・別の検証者・未解決の指摘なし・blocking な仮定なし・Docker など閉じ込めの外の
`allow_delegated`)と、gate が未批准 target への編集を拒否することは変わらない。
**人間の批准が有効なあいだは `fde ratify --delegated` は拒否される**(人間の批准をモデルが上書きしない。spec が変わって失効した後は可。
`ratify = "human"` なら常に不可)。条件を満たさない target は人間の批准のまま。

### target.toml の `[sandbox]`(書き込み許可の追加・閉じ込めの外の検出)

人間が `[sandbox]` に `extra_write_paths`(絶対パス配列。evidence の CMD の書き込み許可に追加)、`outside_commands`(閉じ込めの外で書く語の追加。既定は docker / podman / docker-compose)、`allow_delegated` を書ける。
言語キャッシュは `profiles`(node / python / java)で足せる。既定では批准した sha の root 直下のマーカー(`package.json` / `pyproject.toml` 等 / `pom.xml`・`build.gradle` 等)で自動に決まり、node は `~/.npm` など、python は `~/.cache/pip` など、java は `~/.m2/repository` と `~/.gradle` の `caches`・`wrapper`。人間は `profiles = [...]` で上書き、`[]` で無効にできる。基準はアカウントのホームなので、sudo やコンテナで HOME が違うときは `extra_write_paths` で足す。既定の場所は fde が作り、env 指定の場所は作らない。許可リスト外・state dir 等に触れる場所は exit 2。
相対パス・state dir 系のパス・読めない設定は exit 2(CMD は実行されず何も記録されない。「設定無し」には倒れない)。evidence 記録には `confinement`(`outside` / `undetected`)が残り、`fde report` は outside を「閉じ込めの外で書き込む」と表示する。
**検出は CMD テキストの語による。間接的な呼び出しは検出しない**ので、`undetected` は閉じ込めの内側の保証ではない。`[env]` または `outside_commands` を持つ target は、人間が `allow_delegated = true`(該当セクション。両方あれば両方)を書かない限り `fde ratify --delegated` が拒否され、委任批准後に outside になる CMD の evidence も同じ許可が無ければ exit 2 になる。この許可を model が自分で足してはならない(人間が書く)。

### target.toml の `[env]`(環境のライフサイクル)

テストに環境(DB・コンテナ等)が要る target は、人間が `target.toml` に `[env]`(`reset` / `up` / `ready`、任意で `ready_retries` /
`ready_interval_secs` / `timeout_secs`。各値は `sh -c` 文字列と整数)を書く。`fde evidence red|green|pass` が CMD の前に
reset → up → ready(成功までリトライ)を **閉じ込めの外で** 実行する。失敗・上限時間超過・設定の誤りは CMD を実行せず何も記録せず
exit 2、stderr の先頭が `fde: env-not-ready:`。これは spec/実装の失敗ではなく環境の失敗なので、spec を直さず環境を直す。
`fde report` の `env` 節は実行したコマンドを示し、ledger の完全性は fde が保証しない旨を明記する。モデルはこの設定を書けない。

批准は印を押すだけの手続きではなく、次の 3 段を実行する。

1. **敵対的な検証**: spec の作成者とは**別 agent(可能なら別モデル)**に、spec と仮定を崩しに行かせる(finder≠verifier)。
   確認させること: 決定文書との食い違い・仮定の妥当性と可逆性・完了判定(テスト)が要件を本当に検査しているか・
   抜けている要件・外部仕様への依存。**指摘は逐語の根拠つき**。**辿れなかった指摘は REFUTED ではなく UNVERIFIED**
   (「経路が見つからない」は「経路が無い」ではない)。反証(REFUTED)も同じ水準の逐語引用と経路の追跡で示す。
   **この検証者は `subagent_type: "condukt:condukt-verifier"` で起動する**(2026-12-14 ユーザー裁定。onepass の裁定
   `docs/rulings.md:67` は変更しない。この型は onepass の対象外で、modelguard も許可する。
   `crates/onepass/tests/fde_verifier_spawn.rs` と `crates/modelguard/tests/fde_verifier_spawn.rs` が固定している)。
   web の要件(画面・リンク・ビルド成果物・依存)の GREEN の CMD は `webqa check pages <dir>` / `webqa check security <project-dir>`
   (exit 0 clean / 1 violation / 2 undetermined)を使う。
2. **総合判断**: 検証結果から次の 3 つのどれかに決める。
   - **批准**(verdict の `decision = "ratify"`)
   - **修正して再検証**(仮定の追加・spec の修正のあと、1 に戻る。spec を直すと fingerprint が変わるので検証もやり直す)
   - **人間に Ask**(`decision = "ask"`。この場合は `fde ratify --delegated` は拒否される)
3. **必要なら人間に Ask**(`AskUserQuestion`): 不可逆な判断・外部仕様の確定・検証で解消できない矛盾・判定不能のときに限る
   **例外**であり、毎回の手順ではない。Ask は失敗ではなく、この機能が出す正当な出力の 1 つ。

出口は `fde ratify --delegated --verdict <FILE> [TARGET]`(**ちょうど 1 回の単独呼び出し**。gate が許可するのはこの形だけで、
連結・リダイレクト・置換・`--spec` 併用は拒否される。`--delegated` の無い `fde ratify` は人間専用のまま)。
`<FILE>` は target の外に置く verdict JSON:

```json
{"decision": "ratify", "author": "<spec 作成者>", "verifier": "<検証者。author と別>",
 "rationale": "<批准の根拠>",
 "findings": [{"id": "F1", "claim": "...", "evidence_quote": "<逐語>", "status": "CONFIRMED|REFUTED|UNVERIFIED",
               "resolution": "<CONFIRMED/UNVERIFIED は必須>", "refutation_evidence": "<REFUTED は必須>"}]}
```

fde は次が**すべて**成り立つときだけ記録する(1 つでも欠けると exit 非 0・何も書かない): 設定が delegated-reversible(無い・キー無しを含む。S6)/ target が
linked git worktree(`.git` がファイル) / spec に `blocking = true` の `[[assumption]]` が無い / decision が `ratify` /
author と verifier が非空で別 / findings が非空で全件解決済み(上記必須項目) / target が登録済み。
成功すると `ratification.json` に委任の記録(verifier・author・decision・rationale・verdict の sha256・仮定の数)を残し、
verdict を state dir に `ratify-verdict.json` として複製する。`fde status` は `delegated` と出し、`fde report` は
「批准の根拠」(仮定一覧・検証者の指摘・rationale・未解決事項)を 1 か所に載せる。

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

1. **テスト agent**(Task で起動、実装はさせない)に、`acceptance` を突くテストを target 内に書かせる。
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

1. 実装は `condukt` / `condukt-loop` に委譲し、target の worktree で行う。**テスト agent とは別の agent** にする。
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

## 環境依存のテスト(アプリを作るとき)

**アプリを作る課題では、起動して確かめる要件を 1 つ以上置く。** spec の要件に `kind = "smoke"`(任意で `timeout_secs`、整数 1〜3600、既定 120)を書くと、その CMD は新しいプロセスグループ(Linux は新しい PID 名前空間も)で走り、上限時間を超えたら止めて exit 2、CMD が終わったら裏に残ったプロセスを fde が止める。CMD は 1 本のシェルコマンドで、サーバを裏で起動し、待ってから `curl` で確かめる(例: `./server & for i in $(seq 1 30); do curl -fsS localhost:8080/health && exit 0; sleep 1; done; exit 1`)。後片付けは fde がするので CMD に kill を書かなくてよい。完了は通常の要件と同じ RED→GREEN で、`type: existing|new|legacy|web` の spec は現 epoch で smoke 要件の GREEN が 1 つ以上なければ `fde report` が完了にしない(`type: harness` と type 無しは要求しない)。GREEN は CMD が 0 で終わったことだけを示すので、起動したことを CMD の中で確かめる(`curl -f` や `grep` の終了コードで)。限界: macOS では `setsid` で抜けたプロセスは止まらず、docker など外のデーモンは止まらない。人間は target.toml の `[smoke] required = false` で外せる(モデルは書けない。外すと report に `起動確認: 人間が外した (target.toml)`)。smoke 要件が満たされると report に `起動確認: 満たした (R<id> の GREEN)` が出る(複数なら spec 順で最初の要件 id)。

アプリのテストには、特定の OS・環境でしか動かないものがある(例: macOS の `chflags`・Keychain、Windows のパス)。
**回帰ガードは `kind = "guard"` と宣言する。** spec の要件に任意キー `kind = "guard"` を書くと、その要件は現 epoch の PASS が 1 件あれば完了になる(RED→GREEN でも完了)。`kind` の無い通常の要件は RED→GREEN が要り、PASS のみは未完了のまま。`guard` 以外の値は `fde begin` / `fde intake` が exit 2 で拒否する。guard に RED を記録したら、GREEN を取るまで unresolved。

新しい要求が既存の guard の振る舞いを意図して変えるときは、その guard の要件に `overridden_by = ["R1"]`(変える要件 id の配列)と `override_note = "理由"`(非空)を書く。存在しない id・自己参照・guard でない要件への付与・note 欠落/空・型不正は `fde begin` / `fde intake` が exit 2 で拒否する。`fde report` と `fde deliver` の test-spec.md に表示されるだけで、guard の完了判定(PASS で完了)は変わらない。
いつ guard にするか: 既に満たされている性質を回帰から守る要件だけ。新しい振る舞いを足す要件は通常の要件にして RED→GREEN を取る。迷ったら通常の要件にする(PASS で完了にするのは、失敗を先に確かめない分だけ証拠が弱いため)。
`fde report` は guard 行に `回帰ガード（PASS で完了）` と出し、`fde deliver` の文書と完了レビュー entry にも guard であることを示す。

別の環境で落ちたとき、それを実装の失敗と取り違えない。次の 3 つを守る。

1. **理由つきスキップにする。** 動かない環境では、理由を書いて明示的にスキップする。テスト本体の先頭で早期 return して pass にしない
   (何も検証していない pass になる)。Rust は `#[cfg_attr(not(target_os = "macos"), ignore = "理由")]`、
   Python は `@pytest.mark.skipif(..., reason="理由")`(skipif)、JS/TS は `test.skip`(または環境で分ける条件付き skip)。
   スキップは「この環境では実行していない」と報告に書く。通ったとは書かない。
2. **要件に `platforms` を宣言する。** 要件が特定の OS でしか実行できないなら、spec の要件に `platforms = ["macos"]` を書く。
   宣言外の OS では `fde evidence` が CMD を実行せず `fde: env-mismatch:` で exit 2 になり、`fde report` / `fde evidence verify` は
   その要件を `not runnable here (environment)` として挙げる(unmeasured ではない)。別 OS の環境で RED→GREEN を取る。
   別 OS で取った記録は、下の「別マシンの記録を合算する」で取り込める(取り込まない限り not runnable のまま完了にならない)。
3. **失敗を本物と判断する前に分類する。** 失敗したら `fde run classify` にかけ、`run-elsewhere`(env-mismatch)なら
   実装の失敗ではなく環境の不一致として扱い、宣言した OS で実行する。

### 別マシンの記録を合算する(`fde evidence export` / `fde evidence import`、T22)

別 OS のマシンで要件の RED→GREEN を記録し、そこで `fde evidence export --out FILE [TARGET]` を実行する(FILE は新規の
ファイル。target の中・fde の state dir の中・既存ファイルは拒否される)。export したファイルを手元のマシンへ運ぶ。
運び方(コピー・共有ストレージなど)は fde の範囲外で、fde はファイルの内容だけを検査する。手元で
`fde evidence import --file FILE [TARGET]` を実行する。検査を 1 件でも通らなければ何も取り込まれない(全件か無しか)。

取り込めるのは、手元で実行できない要件、つまり spec で `platforms` を宣言し、そこに今の OS が含まれない要件の記録だけである。
`platforms` の無い要件や今の OS を含む要件の記録を含むファイルは import が拒否する(手元で取れる記録は手元で取る)。
`fde report` は取り込んだ記録が 1 件でもあれば「取り込んだ記録: N 件」の節を出し、それに依存して完了した要件を挙げる。

取り込んだ記録は自己申告である。fde は書き出し元で CMD が実行されたことを確かめられない(export ファイルは偽造できる)。
機械判定するのは整合性(fingerprint・HEAD の範囲・platforms・kind と exit_code・author の分離・重複)だけで、
完了レビュー entry に件数・要件・書き出し元の OS とホスト名を載せ、人間が事後にレビューする。import の記録の信用を
fde の判定として報告しない。「テストで確かめた」ではなく「別マシンの自己申告を取り込んだ」と書く。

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
2. **聞かずに** merge し、`fde push-grant --delegated --verdict <FILE> <remote-url> <ref> <sha>` で push の許可を AI が決めて取り(人間の
   Ask 画面は出さない)、push する。人間の同意を待たない。push-grant の前提(verdict ファイル・push.toml の許可・検証者の分離)は
   push-grant の docs を読む。**検証者の identity は自己申告(self-declared)であり、fde は本人確認しない**。push してよい remote は
   `<pw_dir>/.fde/push.toml` に書く: `remotes = ["<remote-url>", ...]`。`push.toml` は gate の対象外で、モデルが書いてよい(2026-12-14 ユーザー裁定。
   無い・読めない・`remotes` が無い場合は委任 push-grant が拒否される)。人間が確実に止めたいときの上書きは、人間が
   `<pw_dir>/.fde/push-human.toml` に `push = "human"` と書く(モデルは書けない。`push-grants` も同様に保護)。
   push の権限そのものを問う Ask は出さない。Ask は何を作るかと作業上の不明点だけ。
3. `fde deliver [TARGET] --out DIR`(DIR は target と fde の state dir の外の既存のディレクトリ)を実行する。`test-spec.md`・
   `test-report.md`・`traceability.csv` の 3 点が書かれ、stdout にその 3 パスが出る。`fde report` が 0 になった最初の時点(または委任 push-grant の時点)
   で、**完了レビュー entry**(`overwatch record-finding`、source `fde-deliver`、finding-id = spec fingerprint。仮定・検証者の指摘・
   未解決/判定不能の項目・根拠を載せる)が 1 つだけ記録される。記録に失敗すると deliver / push-grant は exit 2 で何も書かない。
   exit 1(dirty な GREEN・dirty な作業ツリー・衝突)・exit 2(判定不能)では何も書かれない。**書かれた文書は納品前に人が読む**
   (伏せ字は既知の形式だけで、完全ではない)。`fde status` は記録済みの entry id を出し、`fde run next` は完了した委任 target に `deliver` を返す。
4. **登録を外す `fde forget [TARGET]` は最後の手順**: `fde deliver` が納品文書を書き終え、完了レビュー entry が記録済みになってから実行する
   (deliver 前は人間の Ask `削除する` 経路のまま)。merge・push・`fde deliver` がすべて終わってから実行する。

### 判定不能(exit 2 / undetermined)の項目は止めずに記録し、自動で merge も push もしない

要件の記録が読めない・`fde evidence` が exit 2 になるなど、判定不能(undetermined)になった項目は、**人間に聞いて止まらない**。fde はその要件を
`undetermined`(RED / GREEN / failed とは別。理由を逐語で)と記録し、`depends_on` で依存していない独立な要件は進める(`fde run next` は未完了・
判定不能の要件に依存する要件を出さない)。判定不能の項目が 1 つでもあれば run は完了ではない(`fde report` は 0 にならず、`fde deliver` は拒否する)。
**その項目の作業は自動で merge せず、自動で push もしない**(これは**この手順の指示であって、fde 自身の仕組みではない**: コードは強制しない。
守るのはこの手順を読んだ agent で、完了レビュー entry にもそう書かれる)。判定不能の理由はレビュー entry に逐語で載り、人間が事後に判断する。

### 人間に聞いて止まってよいのは次の 3 つだけ

1. **仕様の判断の Ask**: blocking な仮定、解消できない矛盾(spec-judgment)。
2. **`ratify = "human"` と書いた target**: 人間の批准を AskUserQuestion で得る。
3. **戻せない・外に出る操作の Ask**: delete(削除)、production(本番)、payment(支払い)、external send(外部送信)、customer submission(顧客への提出)。

これ以外(最終確認・merge・push の許可・判定不能の項目)では止めない。

## 未批准 target・納品・後始末の細かい挙動(fde-t16)

読み取りだけの fde 呼び出し: 未批准 target があっても、`fde --version`・`fde -V`・`fde --help`・`fde -h`・`fde help` の単独呼び出し(引数はこの 1 語だけ。呼び出し名は PATH の `fde` か plugin bin の絶対パス)は gate が通す。`fde help ratify` や連結・リダイレクト・環境変数の前置は従来どおり拒否される。fde の版や使い方を確かめるのに登録や批准は要らない。

未批准 target から抜ける: cwd が未批准 target の中でも、`cd <絶対パス>` の単独呼び出し(引数は 1 つ、オプション・引用符・`.`/`..` の要素なし)は、そのパスが実在するディレクトリで、解決した結果が登録済みのどの target・state dir・push-grants の中でもなければ通る(例 `cd /tmp`)。抜けたあとの cwd は target の外なので、続く呼び出しはその cwd と語で判定される。EnterWorktree はセッション全体を別の worktree に隔離する操作なので、未批准 target から抜ける手段には使わない。抜けるには `cd` を使う。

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
- `deliver`: 0 納品文書 3 点を書いた(`report` が 0、完了レビュー entry を記録できた、最後の GREEN と作業ツリーが clean。最終確認は無い)/ 1 拒否(上のどれかが不成立・DIR が不適切・既存ファイルと衝突)/ 2 判定不能(記録が読めない・git が答えられない・`--out` 無し)。1 と 2 では何も書かない。
- `status`: 0 批准済み / 1 未批准(target が消えた〈gone〉場合も 1)/ 2 判定不能。`evidence verify`: 0 完了(全要件 RED→GREEN(回帰ガードは PASS でも可))/ 1 欠け(PASS のみを含む)/ 2 判定不能。
- `forget`(`target.toml` は人間の設定なので**消えずに残る**〈stderr に出る〉。残った `target.toml` だけのエントリは「未登録」。削除は `target.toml` 以外の状態ファイルを先に消し `registration.json` を最後に消すので、途中で失敗すると exit 2 で登録は残る〈状態ファイルの一部だけが消えていることはある。もう一度 `forget` する〉。同一プロジェクトで証跡ゼロ、または `fde deliver` の後で完了レビュー entry が記録済みのときだけ単独で可。それ以外は Ask `削除する` のあと `fde forget --by-ask`): 0 削除 / 1 未登録・承認なし(`--by-ask`)/ 2 判定不能。
- `gate`: 0 allow / 2 deny。引数エラー(clap)も 2。どれも 2 は pass ではない。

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
