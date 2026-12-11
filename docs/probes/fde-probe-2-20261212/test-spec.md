# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを 「REDACTED」の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: ` fde-deliver `
- 仕様 ID: ` fde-deliver `
- 仕様 fingerprint (sha256 の全 64 桁): ` d1a48217814a399de626922031ee28536a3f5dcb88696eb3ec5bf5a0bb9152c5 `
- 仕様の証跡 ID: SPEC-d1a48217814a

## 3. 試験項目

### R1

- 要件文 (SPEC-d1a48217814a-R1): `` `fde deliver [TARGET] --out DIR` は、`fde report` が exit 0(批准済みかつ全要件が RED→GREEN)で、委任批准の target では `最終確認: 済` で、現在の epoch の各要件の、RED を記録した CMD ごとの最後の GREEN が dirty でなく、deliver 時点の target 作業ツリーが dirty でない(未追跡ファイルを含む)ときだけ 3 文書を書いて exit 0。後から取った同じ CMD の clean な GREEN は dirty な GREEN を解消する(CMD ごとの『最後の GREEN』で判定)。dirty な RED は拒否しない(R4 で件数を開示)。判定済みの未完了・拒否(report が exit 1 になる状態、委任批准で `最終確認: 待ち`、最後の GREEN が dirty、納品時点の作業ツリーが dirty)は exit 1。stderr に固定接頭辞 `fde deliver:` と理由(該当する要件 ID と記録の EV ID、または `最終確認: 待ち`、または dirty)を出す。判定不能(ledger・登録・批准記録・spec・accept-answer が読めない/壊れている、HEAD 来歴を比較できない、作業ツリーの dirty を git が答えられない、最終確認を判定できない、counted な記録の dirty が不明)は exit 2、同じ接頭辞。`--out` 無しは引数エラーで exit 2。exit 0 以外では何も書かず stdout に何も出さない(下書き・透かし付きも無し。A2)。成功時の stdout は書いた 3 ファイルのパスを test-spec.md, test-report.md, traceability.csv の順に 1 行ずつ。 ``
- 受入基準:
  1. ` 完了済みの人間批准 target(ledger はテストが直接書く)で deliver は exit 0、DIR に 3 ファイルだけが増え、stdout はその 3 パスを上の順に 1 行ずつ出し、stderr は空 ` (SPEC-d1a48217814a-R1-A1)
  2. `` 委任批准(既定)で全要件 RED→GREEN だが同意未記録のとき exit 1、stderr に `fde deliver:` と `最終確認: 待ち`、DIR に何も増えない。同意(`fde ask-record` 経由の `同意する`。delegate_by_default_s6.rs と同じ実経路)を記録すると exit 0。同意後に spec の再批准・ledger への記録追加・target のコミット・未追跡ファイル追加のいずれかを行うと再び exit 1 `` (SPEC-d1a48217814a-R1-A2)
  3. ` dirty な GREEN(最後の GREEN の dirty=true)の ledger で exit 1、stderr に要件 ID と EV ID、DIR に何も増えない。続けて同じ要件に同じ CMD の clean な GREEN を ledger に足すと exit 0。dirty な RED のあと clean な GREEN は exit 0 ` (SPEC-d1a48217814a-R1-A3)
  4. ` 1 つの要件に 2 つの RED の CMD(CMD1・CMD2)があり、CMD1 の最後の GREEN が dirty、CMD2 の最後の GREEN が clean の ledger は exit 1(stderr に CMD1 の GREEN の EV ID)。CMD1 に clean な GREEN を足すと exit 0 ` (SPEC-d1a48217814a-R1-A4)
  5. ` report が exit 1 の各状態(未批准・批准後の spec 変更・RED のみ・証跡なし・PASS のみ)で deliver も exit 1、DIR に何も増えず、unresolved/unmeasured/PASS のみのときは stderr に該当要件 ID。性質: テストが用意する各状態で『deliver が exit 0 ⇔ report exit 0 かつ(委任批准なら最終確認: 済)かつ last GREEN が clean かつ作業ツリーが clean』 ` (SPEC-d1a48217814a-R1-A5)
  6. `` ledger は完了・clean のまま target に未追跡ファイルを 1 つ置くと exit 1(`fde deliver:` と dirty を含む)、消すと exit 0。git に dirty を答えさせない状態(`.git` の index を壊す等)で exit 2、`fde deliver:` で始まり何も書かれない `` (SPEC-d1a48217814a-R1-A6)
  7. `` evidence.json が壊れている(不正 JSON・未知 schema・ディレクトリに差し替え・読み取り権限なし)、委任批准で accept-answer.json が壊れている、のとき exit 2、`fde deliver:` で始まり、DIR に何も増えない。exit 1(待ち)と取り違えない `` (SPEC-d1a48217814a-R1-A7)
  8. `` `--out` 無しは exit 2 で何も書かない。注意: 存在しないサブコマンドも clap が exit 2 を返すので、exit 2 を断言する各テストは stderr の接頭辞 `fde deliver:` まで検査し、同じファイルに必ず exit 0 の正例(実装前に RED になるもの)を含める。要件ゼロの spec は exit 1 か 2 で何も書かない `` (SPEC-d1a48217814a-R1-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - ` cargo test -p fde --test deliver_gate ` (失敗確認 EV-1 / 合格確認 EV-7)

### R2

- 要件文 (SPEC-d1a48217814a-R2): `` 書き込み先は `--out DIR`(既存のディレクトリ。無ければ exit 1)の中の固定名 test-spec.md / test-report.md / traceability.csv の 3 つだけ。DIR が target 内(symlink・`..` 経由を含む。正規化したパスで判定)または fde の state dir 内なら exit 1 で何も書かない。先に 3 つの宛先をすべて調べ、生成内容とバイト一致する既存ファイルはそのまま(書き換えない)、1 つでも異なる・symlink・通常ファイル以外があれば、何も書かず exit 1 で衝突したパスを stderr に出す(他人のファイルを上書きしない。--force は無い。A1)。そのあと書き、書き込みに失敗したらこの実行が作ったファイルを消して exit 2(クラッシュ時の原子性は主張しない)。DIR 内のそれ以外には触れない。deliver は target(追跡・未追跡・.git)と fde の state(ledger・批准・accept-answer・登録)を書き換えない。 ``
- 受入基準:
  1. ` target・state dir の外の既存空ディレクトリを --out にすると、DIR は 3 ファイルだけ増える(一時ファイルが無い) ` (SPEC-d1a48217814a-R2-A1)
  2. `` --out が target の root・配下・target 内を指す symlink・`..` 経由、または fde の state dir 配下、のいずれでも exit 1 でそのパス先に何も作られず、target の全ファイルのバイト列は実行前と同じ。存在しない --out・通常ファイルの --out も exit 1 で何も作らない `` (SPEC-d1a48217814a-R2-A2)
  3. ` DIR に他人の test-report.md(生成内容と異なる)が先にあると exit 1、stderr にそのパス、その中身は不変、他の 2 つは作られない。traceability.csv が他人のファイルを指す symlink のときも exit 1 で symlink 先は不変、他の 2 つも作られない。DIR 内の無関係なファイルは不変 ` (SPEC-d1a48217814a-R2-A3)
  4. ` 同じ入力で deliver を 2 回続けると 2 回目も exit 0、3 ファイルのバイト列と mtime は 1 回目のまま ` (SPEC-d1a48217814a-R2-A4)
  5. `` DIR を書き込み不可(0555)にすると exit 2、stderr が `fde deliver:` で始まり、DIR に何も増えない。2・3 つ目の書き込みだけを失敗させる手段が無ければ、その経路(作ったファイルの削除)は未観測と報告に書く `` (SPEC-d1a48217814a-R2-A5)
  6. `` deliver の前後で、ledger・ratification.json・accept-answer.json・registration.json のバイト列、target の全ファイル、`fde report` の出力(`最終確認: 済` を含む)が同じ `` (SPEC-d1a48217814a-R2-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - ` cargo test -p fde --test deliver_placement ` (失敗確認 EV-2 / 合格確認 EV-8)

### R3

- 要件文 (SPEC-d1a48217814a-R3): `` 記載は証跡 ID に紐づく。ID は 3 種類。(a) ledger の記録: `EV-<n>`、n は evidence.json の records 配列での 1 始まりの位置(旧批准の記録も位置に数える。ledger は追記のみ)。(b) 仕様由来: `SPEC-<spec fingerprint の先頭 12 hex>`(spec 全体)、`SPEC-<12hex>-<要件ID>`(要件文)、`SPEC-<12hex>-<要件ID>-A<n>`(n 番目の受入基準、1 始まり)。(c) コミット: 40 桁の git オブジェクト名。ledger の schema は変えない(A3)。ID を持たなければならない記載行は 2 種類だけ: test-report.md の『要件別結果』表の本体行、test-spec.md の要件ごとの節(`### <要件ID>` 見出しとその SPEC 行)。それぞれの ID は traceability.csv の行(EV)・spec(SPEC)・target のコミットのいずれかに解決する。固定文と『対象』『総括』の行は ID を要しない(固定文は target の結果を述べない)。ID の位置が ledger の記録数を超える・要件 ID が `[A-Za-z0-9._-]+` に合わない場合は exit 2。 ``
- 受入基準:
  1. `` traceability.csv の `証跡ID` 列は、ledger(テストが直接書く)の対応する記録の 1 始まりの位置を使った `EV-<n>` に全行一致する。旧批准の記録を含む ledger でも、現在の epoch の記録の n は ledger 内の実際の位置のまま(欠番が出てよい) `` (SPEC-d1a48217814a-R3-A1)
  2. ` 同一内容の記録を 2 つ並べて書いても 2 行とも出力され ID は異なる。記録を末尾に 1 つ足しても既存行の ID は変わらない ` (SPEC-d1a48217814a-R3-A2)
  3. `` 要件別結果の表の本体行はどれも `EV-` ID を持ち、すべて csv に存在する。test-spec.md の各 `### <要件ID>` 節は `SPEC-<12hex>-<要件ID>` を持ち、12hex は ratified spec の sha256 の先頭と一致する。受入基準の項目は `SPEC-...-A<n>` を持つ。コミット ID は `git cat-file -t` で commit と答える `` (SPEC-d1a48217814a-R3-A3)
  4. `` 受入基準の無い要件は、空欄にも推測の補完にもせず『仕様に記載なし』と SPEC ID 付きで書く。要件 ID が `R 1`・`R/1` の spec は exit 2 で何も書かない `` (SPEC-d1a48217814a-R3-A4)
  5. ` 固定文の検査: 要件 ID・受入基準・合否が異なる 2 つの target の出力で、データ由来でない行(固定文)がバイト一致する ` (SPEC-d1a48217814a-R3-A5)
  6. ` test-report.md の固定文(読み方)に、EV-n が ledger の何番目の記録かを示す旨と SPEC ID の意味が書かれている ` (SPEC-d1a48217814a-R3-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - ` cargo test -p fde --test deliver_ids ` (失敗確認 EV-3 / 合格確認 EV-9)

### R4

- 要件文 (SPEC-d1a48217814a-R4): `` 3 文書の中身。traceability.csv: UTF-8・先頭 BOM・CRLF(A8)、全フィールドを二重引用符で囲み内部の `"` は二重化、列は固定の 6: 要件ID, 試験コマンド, 結果, 終了コード, コミット, 証跡ID。行は現在の epoch の記録だけ(旧批准の記録は載せない)を『spec の要件順 → ledger 順』で 1 件 1 行。結果 = 失敗を確認(red で exit≠0)|合格(green で exit 0)|合格(失敗確認なし)(pass で exit 0)。kind と終了コードが矛盾する記録、空のセルになる記録は exit 2。コミット = 記録の head の 40 桁。test-spec.md と test-report.md: UTF-8・BOM 無し・LF・日本語で、fde を知らない顧客が読める。test-spec.md は固定構成 `# テスト仕様書` / `## 1. この文書について`(用語: 要件・受入基準・失敗確認(RED)・合格確認(GREEN)・適合済み(PASS)・証跡 ID・伏せ字)/ `## 2. 対象`(対象リポジトリ名=target root の basename、仕様 ID、仕様 fingerprint の全 64 hex)/ `## 3. 試験項目`(要件ごとに `### <要件ID>`、要件文、受入基準の番号付き一覧、成績に数える記録の試験コマンドと EV ID)。test-report.md は固定構成 `# 試験成績書` / `## 1. この文書について`(EV ID の意味を含む)/ `## 2. 総括`(要件数、合格した要件の数、未コミットの作業ツリーで取った記録の件数と EV ID(コミットからは再現できない)、閉じ込めの外で実行した記録の件数、伏せ字を行った記録の件数、対象外の旧批准の記録の件数、納品時点の HEAD の 40 桁、記録のコミットが納品時点の HEAD と異なる記録の件数。各行は件数のみで、該当 EV ID を併記してよい)/ `## 3. 要件別結果`(表: 要件ID | 結果 | 失敗確認 | 合格確認 | 適合済み。後ろ 3 列は EV ID のコンマ区切り、無ければ `なし`)/ `## 4. 記録されていないこと`(固定文: テストの出力と実行日時は ledger に無く記載しない、伏せ字は既知の形式の best-effort で完全ではなく、納品前に人が読んで確認する前提、記録の HEAD 以降の変更は試験されていない、閉じ込めの検出は語による)。どの文書にも日付・時刻・署名欄を書かない。 ``
- 受入基準:
  1. ` csv のヘッダ行が上の 6 列と一致し、全行 6 列、BOM(EF BB BF)で始まり、行末は CRLF、空セルが無い(自前の RFC 4180 パーサで検査してよい)。R1: RED→GREEN、R2: PASS→RED→GREEN の ledger で、行の並び・結果・終了コード・コミット(ledger の head と一致する 40 桁)が期待どおり。同じ要件の記録が複数(RED 2 回→GREEN)でも全記録が行になる ` (SPEC-d1a48217814a-R4-A1)
  2. `` 旧批准の記録を含む ledger で、csv に旧記録の行は無く、test-report.md の `対象外の旧批准の記録` の件数が旧記録の数と一致する。red で exit 0・green で exit 1 の手書きの ledger は exit 2 で何も書かない `` (SPEC-d1a48217814a-R4-A2)
  3. `` 2 つの md の見出し行(`#` で始まる行)が、データ由来の `### <要件ID>` を除いて上の固定構成と完全一致し順序も同じ。BOM 無し・LF のみ・末尾改行あり。用語節に上の用語がすべて載る。日付・時刻・署名欄が無い `` (SPEC-d1a48217814a-R4-A3)
  4. ` test-spec.md の要件ごとの節が spec の要件順に並び、要件文・受入基準(R5 の変換後)・成績に数える記録の試験コマンドを持つ。番号付き項目の数 = spec の acceptance の数 ` (SPEC-d1a48217814a-R4-A4)
  5. `` 総括の件数が ledger から数えた値と一致する: 未コミットの作業ツリーで取った現在 epoch の全記録(RED・GREEN・PASS。ledger に RED(clean)・dirty な GREEN・clean な GREEN がある場合は 1 件で、その EV ID が列挙される。この ledger の deliver は R1 により exit 0 で、dirty GREEN は後の clean GREEN に置き換わっている)、`outside_commands` に当たる CMD の記録(confinement=outside)、伏せ字を行った記録、旧批准の記録。0 件のときも `0 件` と書く(行を省かない) `` (SPEC-d1a48217814a-R4-A5)
  6. `` 納品時点の HEAD の行が `git rev-parse HEAD` と一致する。記録の head が HEAD と異なるとき(deliver 前に clean にコミットして進める)、件数に数えられ、deliver は exit 0 のまま(A9) `` (SPEC-d1a48217814a-R4-A6)
  7. `` 要件別結果の表の合格確認列の EV ID が csv の同じ要件の green 行の `証跡ID` と一致する。固定文の『記録されていないこと』が伏せ字の限界と『納品前に人が読む』旨を述べる `` (SPEC-d1a48217814a-R4-A7)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - ` cargo test -p fde --test deliver_documents ` (失敗確認 EV-4 / 合格確認 EV-10)

### R5

- 要件文 (SPEC-d1a48217814a-R5): `` 記録されたコマンドと spec の文(要件文・受入基準)は信頼できない入力として扱い、3 文書への出力前に(1)伏せ字、(2)制御文字の可視化、(3)形式ごとのエスケープをこの順で行う。(1) 伏せ字: 全テキストに、絶対ホームパス(環境変数 HOME・passwd のホーム・`/Users/<名前>`・`/home/<名前>`)→`~`、target root→`<target>`、fde の state dir→`<fde-state>` の置換と、固定形式の秘密(A6 の形式 1)の値の `[REDACTED]` 置換を行う。キー名規則(A6 の形式 2)は試験コマンドにだけ適用し、要件文・受入基準には適用しない(F7)。キー名は残し値だけ置換する。40 桁・64 桁の hex と EV/SPEC ID はエントロピー推定で伏せない。(2) 制御文字(NUL を含む C0・DEL・C1・U+2028/2029・U+200B-200F・U+202A-202E・U+2066-2069・U+FEFF。CSV セル内の LF/CR/TAB は保持)は `<U+XXXX>` の可視表記に置換。(3) CSV: 数式として解釈されうるセル(先頭の空白を除いた最初の文字が `=` `+` `-` `@` TAB CR のいずれか)の先頭に `'` を付ける(終了コード `-1` も)。Markdown: データ由来の文字列はすべてコードスパンに入れる(区切りの backtick 列は本文中の最長の backtick 列より 1 長く、前後に空白)、表セル内の `|` は `\|`、改行は空白 1 つ。fde の固定文以外のどこにも、生の HTML・リンク・画像・見出しとして解釈される文字列を出さない(A7)。 ``
- 受入基準:
  1. `` 試験コマンドが `=cmd|' /C calc'!A0`、`+1`、`-2+3`、`@SUM(1)`、TAB で始まる文字列の ledger で、csv の該当セルが `'` で始まり元の文字列はその後ろに残る。終了コード `-1` のセルは `'-1`。引用符・カンマ・CRLF を含むコマンドは csv で往復して元に戻る(伏せ字の対象外のもの) `` (SPEC-d1a48217814a-R5-A1)
  2. `` 要件文・受入基準に `<img src=x onerror=alert(1)>`、`[x](http://evil.example)`、`![p](http://evil.example/p.png)`、`| a | b |`、`# 見出し`、改行 + `## 3. 偽の節`、`<!--`、`&amp;`、3 連 backtick が入る spec で、2 つの md の見出し行集合は固定構成のまま、各ペイロードはコードスパンの内側にだけ現れ、表の行はどれも同じ数の非エスケープ `|` を持つ `` (SPEC-d1a48217814a-R5-A2)
  3. `` bidi 制御(U+202E)・NUL・ESC・U+FEFF を含むコマンドは、3 文書のどこにも生の制御文字を残さず `<U+202E>` 等の可視表記になる(バイト列の検査) `` (SPEC-d1a48217814a-R5-A3)
  4. `` HOME をテスト用の偽ホームにし、コマンドと要件文に `<偽HOME>/.ssh/id_rsa`、`~/x`、`~/y`、target root・state dir の絶対パスを含めると、3 文書のどこにもこれらの文字列(実 HOME を含む)が現れず、正規表現 `/(Users|home)/[^/ ]+` にも当たらない。`~`・`<target>`・`<fde-state>` に置換される `` (SPEC-d1a48217814a-R5-A4)
  5. `` コマンドに AKIA 形式・ghp_ 形式・sk- 形式・JWT・`--token abc`・`API_KEY=abc`・`Authorization: Bearer abc`・`https://u:[REDACTED]@host/`・PEM 秘密鍵ヘッダを含めると各値だけが `[REDACTED]` になり元の値はどこにも無い。キー名は残る。`test_value=1` のような秘密名を含まない代入は伏せない。`auth=1`(`authorization` を含まない)は伏せない `` (SPEC-d1a48217814a-R5-A5)
  6. `` 要件文に AKIA 形式の文字列があれば `[REDACTED]` になり、要件文の `API_KEY=abc` は伏せられない(キー名規則は試験コマンド限定)。コマンド中の 40 桁・64 桁の hex は伏せられない `` (SPEC-d1a48217814a-R5-A6)
  7. ` 伏せ字を行った記録の件数が test-report.md の総括にあり、固定文が『既知の形式のみ。それ以外の秘密は伏せられない』旨を述べる。伏せ字の網羅性そのものは検査できないと報告に書く ` (SPEC-d1a48217814a-R5-A7)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - ` cargo test -p fde --test deliver_unsafe_text ` (失敗確認 EV-5 / 合格確認 EV-11)

### R6

- 要件文 (SPEC-d1a48217814a-R6): ` (spec 作成者の決定。canon に根拠なし。A13)同じ入力からは同じバイト列を出す。入力 = ratified spec のバイト列・ledger の記録(JSON のキー順・空白に依らない)・批准記録・同意記録・target の HEAD と作業ツリー。出力は時刻・日付・乱数・pid・--out のパス・cwd・環境変数 TZ/LANG/LC_ALL・HashMap の反復順に依存しない。集合の出力は要件順・ledger 順で出す。 `
- 受入基準:
  1. ` 同じ target・同じ state で、cwd・--out・TZ・LANG・LC_ALL を変えた deliver を 3 回行い、3 ファイルが sha256 で全て一致する ` (SPEC-d1a48217814a-R6-A1)
  2. ` ledger の JSON を、キー順を逆にし空白・改行を入れて書き直した(意味は同じ)ものでも出力が変わらない ` (SPEC-d1a48217814a-R6-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - ` cargo test -p fde --test deliver_determinism ` (失敗確認 EV-6 / 合格確認 EV-12)
