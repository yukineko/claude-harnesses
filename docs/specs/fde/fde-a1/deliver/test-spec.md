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

- 対象リポジトリ: `fde-a1`
- 仕様 ID: `fde-a1`
- 仕様 fingerprint (sha256 の全 64 桁): `4bde06826849422821707c27297b50fa8c5e950de15c2729dbca72e4d50a1eb7`
- 仕様の証跡 ID: SPEC-4bde06826849

## 3. 試験項目

### R1

- 要件文 (SPEC-4bde06826849-R1): `` `fde ingest check` は req.md の各候補の各引用行（および questions.md の各質問の引用）を、引用元ファイルの指定行（範囲）と逐語で照合し、1 つでも不一致なら exit 1、すべて一致し各候補に引用が 1 つ以上あれば exit 0 とする。 ``
- 受入基準:
  1. `` `cargo test -q -p fde --test a1_ingest_r1_quotes` が exit 0（実装前の RED 時は非 0）。依存する仮定: A1, A2, A3。 `` (SPEC-4bde06826849-R1-A1)
  2. ``全引用が引用元の N〜M 行（`\r` を除き `\n` で連結）の部分文字列として一致し、questions.md も整合する入力で exit 0、stdout が `ok`。`` (SPEC-4bde06826849-R1-A2)
  3. `引用文字列が引用元と 1 文字違う場合、指定行（範囲）の外にだけ存在する場合は exit 1。` (SPEC-4bde06826849-R1-A3)
  4. `行番号が 0・ファイル行数超過・N>M の場合、引用 TEXT が空、または空白だけ（trim して空）の場合は exit 1（空白だけの文字列は任意の行の部分文字列になるため、証拠なしで一致させない。検証者 F2）。` (SPEC-4bde06826849-R1-A4)
  5. `引用が 1 つも無い候補が 1 つでもあれば exit 1。` (SPEC-4bde06826849-R1-A5)
  6. `複数の引用のうち 1 つだけ不一致で残りが一致している場合も exit 1。` (SPEC-4bde06826849-R1-A6)
  7. `exit 1 のとき stderr に該当の候補と引用を 1 件 1 行で列挙し、stdout は空。` (SPEC-4bde06826849-R1-A7)
  8. `questions.md の質問の引用が不一致のとき exit 1。` (SPEC-4bde06826849-R1-A8)
  9. `空白の正規化・大文字小文字の無視・曖昧一致をしない（大文字小文字だけが違う引用は exit 1）。` (SPEC-4bde06826849-R1-A9)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test a1_ingest_r1_quotes` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-4bde06826849-R2): `` `fde ingest check` は `--questions` を、顧客に送れる質問リストとして検査する。ファイルの欠落・空・空白だけ・質問行も `質問なし` 行も無い場合、引用の無い質問がある場合、`質問なし` と質問行が併存する場合は exit 1 とする。 ``
- 受入基準:
  1. `` `cargo test -q -p fde --test a1_ingest_r2_questions` が exit 0。依存する仮定: A1, A3。 `` (SPEC-4bde06826849-R2-A1)
  2. `` `--questions` のファイルが存在しない（NotFound）場合、exit 1 で stderr に理由、stdout は空。 `` (SPEC-4bde06826849-R2-A2)
  3. `` `--questions` が空ファイル・空白だけのファイル、または質問行も `質問なし` 行も無いファイルの場合は exit 1。 `` (SPEC-4bde06826849-R2-A3)
  4. ``質問が 0 件で `質問なし` の行だけがあり、他が整合していれば exit 0。`` (SPEC-4bde06826849-R2-A4)
  5. `` `- ` で始まる質問行に、直下の引用行（`> [src: ...]`）が 1 つも無い場合は exit 1。 `` (SPEC-4bde06826849-R2-A5)
  6. `` `質問なし` の行と `- ` の質問行が併存する場合は exit 1（矛盾。stderr に理由）。 `` (SPEC-4bde06826849-R2-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test a1_ingest_r2_questions` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-4bde06826849-R3): `` `fde ingest check` は判定できない入力（読めない・0 件・解析不能・FILE が一意に解決できない）では exit 2 とし、stdout に `ok` や「問題なし」と読める出力をしない（制限側。空集合を合格にしない）。 ``
- 受入基準:
  1. `` `cargo test -q -p fde --test a1_ingest_r3_undetermined` が exit 0。依存する仮定: A1, A3, A4。 `` (SPEC-4bde06826849-R3-A1)
  2. `` `--source` ファイルまたは `--req` ファイルが、存在しない・ディレクトリ・UTF-8 でない・権限なしで読めない場合は exit 2。 `` (SPEC-4bde06826849-R3-A2)
  3. `` `--questions` が NotFound 以外の理由（ディレクトリ・UTF-8 でない・権限なし）で読めない場合は exit 2。 `` (SPEC-4bde06826849-R3-A3)
  4. `` `--source` が 0 個の場合は exit 2。 `` (SPEC-4bde06826849-R3-A4)
  5. ``req.md に `## ` 候補が 0 個の場合、`--req` が空の場合は exit 2。`` (SPEC-4bde06826849-R3-A5)
  6. `` `> [src:` で始まる行が書式として解析できない場合（番号が数でない・`]` が無い 等）は exit 2。 `` (SPEC-4bde06826849-R3-A6)
  7. ``引用の FILE が `--source` のどれにも一致しない場合、複数に一致する場合（basename 衝突）は exit 2。`` (SPEC-4bde06826849-R3-A7)
  8. `` `## ` 見出しの前にある引用行は exit 2（解析不能）。 `` (SPEC-4bde06826849-R3-A8)
  9. `` `--source` のいずれかが `--req` または `--questions` と同一ファイル（canonicalize 後の同一パス、または同一 basename）の場合は exit 2、stdout 空（自己参照で顧客文書なしに exit 0 になる経路を塞ぐ。検証者 F1）。 `` (SPEC-4bde06826849-R3-A9)
  10. `` `--req` または `--questions` を省略した場合は非 0（clap の usage error か exit 2）で、stdout は空（質問検査が丸ごと飛んで exit 0 になる経路を塞ぐ。検証者 F3）。 `` (SPEC-4bde06826849-R3-A10)
  11. ``exit 2 のとき stdout は空で `ok` を含まず、stderr に理由を逐語で出す。`` (SPEC-4bde06826849-R3-A11)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test a1_ingest_r3_undetermined` (失敗確認 EV-3 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-4bde06826849-R4): `` `crates/fde/skills/fde/SKILL.md` の (a) 把握に「顧客テキストから始める」手順を足し、`crates/fde/README.ja.md` のコマンド表に `fde ingest check` を載せる。 ``
- 受入基準:
  1. `` `cargo test -q -p fde --test a1_ingest_r4_docs` が exit 0。依存する仮定: A1, A5, A6。 `` (SPEC-4bde06826849-R4-A1)
  2. ``SKILL.md に `fde ingest check`・`--source`・`--questions`・`顧客テキストから始める` を含む手順文がある。`` (SPEC-4bde06826849-R4-A2)
  3. ``SKILL.md で `fde ingest check` の記述が `specforge draft` の記述より前にある。`` (SPEC-4bde06826849-R4-A3)
  4. ``SKILL.md の手順が、顧客文書を target と state dir の外に置くこと、req.md と questions.md（各質問に引用元・推測は推測と明記して質問リストへ回す）を書くこと、exit 0 になってから `specforge draft` に進むことを述べている。`` (SPEC-4bde06826849-R4-A4)
  5. ``README.ja.md のコマンド表に `fde ingest check` の行がある。`` (SPEC-4bde06826849-R4-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -q -p fde --test a1_ingest_r4_docs` (失敗確認 EV-4 / 合格確認 EV-8)
