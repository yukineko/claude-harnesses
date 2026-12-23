# fde A1: 顧客テキストからの要件取り込み (`fde ingest check`)

target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-a1（harness の worktree、crate `fde`）。

## 課題

`docs/DESIGN-client-delivery.md:87` の A1 の定義（逐語）:

> **A1** 顧客テキストからの要件取り込み: チケット・議事録・メールを入力に、受け入れ基準候補を**顧客文書の逐語引用付き**で生成。曖昧点は推測で埋めず質問リストとして出力（顧客に送れる形式）。

`docs/ANALYSIS-goal-gap-20261214.md:142`（逐語）:

> - 無かった機能: A1（顧客テキストからの要件取り込み）。`fde intake` は backlog の claim と登録をするだけである。

現状、`crates/fde/skills/fde/SKILL.md:121` の (a) 把握は要件素材 req.md を書く手順しか持たず、顧客文書から始める手順も、
req.md の引用が顧客文書に実在するかを決定論で検査するものも無い（逐語）:

> 2. 要件素材(markdown)を **target の外かつ state dir の外**に書く。例: `~/.local/share/fde-specs/<spec-id>/req.md`。

`crates/fde/src/main.rs:163`（既存の intake の doc comment。新サブコマンドはこれと並ぶ）:

> /// Claim backlog task ID and register the target like `fde begin --spec` (exit 0 ok, 1 refused, 2 undetermined; nothing claimed or registered otherwise).

## 設計方針（オーケストレータの判断。可逆）

- 判断（要件候補を書く・曖昧点を質問にする）は LLM が skill の手順で行う。fde バイナリは決定論の検査だけを持つ。
- 新サブコマンド `fde ingest check --source <顧客文書>... --req <req.md> --questions <questions.md>`。target も state も読み書きしない（純粋な検査）。
- exit 0 = すべて整合 / 1 = 不整合（stderr に該当を 1 件 1 行で列挙）/ 2 = 判定不能。判定不能は制限側（0 にしない）。
  `CLAUDE.md:142`（逐語）: 「エラー時に**空の集合**を返さない。空集合は下流で「検査対象なし ＝ 合格」と読まれる。」

### 書式（req.md）

- 要件候補は `## ` で始まる見出し行 1 本（例 `## C1: 手動承認の追加`）。見出しの下に受け入れ基準候補を書く。
- 引用行は `> [src: <FILE>:<N>] <TEXT>` または `> [src: <FILE>:<N>-<M>] <TEXT>`。`<FILE>` は `--source` で渡したファイルの
  ファイル名（basename）。`<N>` `<M>` は 1 始まりの行番号。`<TEXT>` は 1 行の逐語引用。
- 照合: `<TEXT>` が、引用元ファイルの N〜M 行（`\r` を除き `\n` で連結した範囲）の中に**部分文字列として逐語で**存在すること。
  空白の正規化・大文字小文字の無視・曖昧一致はしない。
- 各候補に引用が 1 つ以上要る。`## ` 見出しの前にある引用行・書式に合わない `> [src:` 行は解析不能。

### 書式（questions.md）

- 質問は `- ` で始まる行 1 本（顧客に送れる日本語）。直下に req.md と同じ書式の引用行（`> [src: ...]`）を 1 つ以上付ける（各質問の引用元）。
- 質問が 1 つも無いときは、`質問なし` だけの行を明示的に書く（空ファイル・空白だけは「欠落」）。

## R1 引用照合

`fde ingest check` は req.md の各候補の各引用行を、引用元ファイルの指定行（範囲）と逐語で照合する。
全引用が一致し、各候補に引用が 1 つ以上あり、questions.md も整合するなら exit 0。
引用文字列が引用元に無い（1 文字違い含む）・指定行（範囲）に無い・行番号が範囲外（0・ファイル行数超過・N>M）・
引用が空・候補に引用が 1 つも無い、のいずれかなら exit 1（該当の候補・引用を stderr に列挙。1 つでも不一致なら残りが一致でも 1）。
questions.md の質問の引用も同じ照合を受ける（不一致は exit 1）。

## R2 質問リスト

`--questions` のファイルが存在しない（NotFound）・空・空白だけ・質問行も `質問なし` 行も無い場合は exit 1（欠落。stderr に理由）。
質問が 0 件で `質問なし` が明示されていれば質問リストとして有効。質問が 1 件以上あるのに引用が無い質問は exit 1。
`質問なし` と質問行が併存する場合も exit 1（矛盾。どちらが真か判定できないため制限側ではなく不整合として扱う）。

## R3 判定不能は 2

`--source` ファイル・`--req` ファイルが読めない（存在しない・ディレクトリ・UTF-8 でない・権限）、`--questions` が NotFound 以外の理由で読めない、
`--source` が 0 個、req.md に `## ` 候補が 0 個（空集合は合格ではない）、`--req` が空、`> [src:` 行が書式として解析できない（番号が数でない・`]` が無い 等）、
引用の FILE が `--source` のどれにも一致しない・複数に一致する（basename 衝突）場合は exit 2 で、stdout に `ok` を出さない。
exit 2 のときは何も「問題なし」と読める出力をしない（stderr に理由を逐語で）。

## R4 SKILL.md / README の手順

`crates/fde/skills/fde/SKILL.md` の (a) 把握に「顧客テキストから始める」手順を足す: 顧客文書を target と state dir の外に置き、LLM が req.md と
questions.md（顧客に送れる日本語。各質問に引用元。推測は推測と明記し質問リストへ回す）を書き、`fde ingest check --source ... --req ... --questions ...` が
exit 0 になってから `specforge draft` に進む。`crates/fde/README.ja.md` のコマンド表にも `fde ingest check` を載せる。
テスト可能な形: SKILL.md に `fde ingest check`・`--source`・`--questions`・`顧客テキストから始める` を含む手順文があり、`fde ingest check` が `specforge draft` より前に書かれていること。
README.ja.md にも `fde ingest check` の行があること。

## 完了判定（要件ごとの CMD。各 R の acceptance にそのまま書く）

- R1: `cargo test -q -p fde --test a1_ingest_r1_quotes` が exit 0（RED 時は非 0）。依存する仮定: A1, A2, A3。
- R2: `cargo test -q -p fde --test a1_ingest_r2_questions` が exit 0。依存する仮定: A1, A3。
- R3: `cargo test -q -p fde --test a1_ingest_r3_undetermined` が exit 0。依存する仮定: A1, A3, A4。
- R4: `cargo test -q -p fde --test a1_ingest_r4_docs` が exit 0。依存する仮定: A1, A5, A6。

各 `[[requirement]]` は依存する仮定の id を `assumptions = [...]` に宣言する。

## 仮定（推測。根拠つき。すべて可逆・blocking でない）

- A1: type: harness（課題の種類。harness 自身の crate `fde` への機能追加）。
- A2: 引用の書式（`> [src: FILE:N] TEXT`、FILE は basename、複数行引用は行範囲 + 1 行の TEXT）はオーケストレータの設計判断で、変えられる。
- A3: 照合は逐語の部分文字列一致のみ。意味的な妥当性（引用が要件候補を本当に支えるか）は検査しない。LLM の判断領域。行は `\n` で分割し、末尾改行による最終の空行は数えない。`## `・`- `・引用行・`質問なし` 以外の行は無視する。
- A4: exit 0 のとき stdout に `ok` を出し、exit 1 / 2 のとき stdout は空。診断は stderr のみ。NotFound の扱い: `--questions` は 1（欠落）、`--source` / `--req` は 2。
- A5: version の micro bump（crates/fde の Cargo.toml / plugin.json / marketplace.json の lockstep）は実装工程の手順であって requirement ではない。
- A6: R4 のテストは文言の存在検査にとどまる（手順が実際に守られるかは検査しない）。
