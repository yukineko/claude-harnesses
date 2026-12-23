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

- 対象リポジトリ: `fde-t20`
- 仕様 ID: `fde-t20`
- 仕様 fingerprint (sha256 の全 64 桁): `2f05a105738e67eac0da31b869942fa41a0cbba72a141fa76b1bfa51ae106b5f`
- 仕様の証跡 ID: SPEC-2f05a105738e

## 3. 試験項目

### R1

- 要件文 (SPEC-2f05a105738e-R1): ``Linux の `fde evidence red|green|pass` は CMD と preflight を実行する bwrap に新しい procfs（`--proc /proc`）を mount する。これにより CMD の中で実行した `fde evidence`（入れ子の bwrap）が uid map を設定でき、preflight を通る。閉じ込め（許可リスト外への書き込みの失敗）は変わらない。``
- 受入基準:
  1. ``外側の `fde evidence` の CMD の中で別の fixture target に対する `fde evidence red` を実行すると、内側の preflight が `bwrap: setting up uid map: Read-only file system` で失敗せず、内側の RED が記録される（内側 exit 0）。現行実装では内側が exit 2 になることで RED を取る。`` (SPEC-2f05a105738e-R1-A1)
  2. `同じ外側 CMD の中で、許可リスト外（外側の私有 TMPDIR の親など、外側で書けないディレクトリ）への書き込みは今どおり失敗する（閉じ込めが緩んでいないことの回帰確認）。` (SPEC-2f05a105738e-R1-A2)
  3. ``外側 CMD の中で、`/proc/self/root/<許可リスト外の既存ディレクトリ>/x` への書き込みと `/proc/sys/kernel/hostname` への書き込みが失敗し、同じ CMD の中で許可リスト内（私有 TMPDIR）への書き込みは成功する（`--proc` 固有の経路で閉じ込めが破れないことの検査。対で見る）。`` (SPEC-2f05a105738e-R1-A3)
  4. ``Linux の bwrap 引数に `--proc /proc` が含まれる（補助。挙動の検査は上の項目）。evidence.rs 冒頭 doc、src/evidence/bwrap.rs の doc、crates/fde/README.ja.md:32 の bwrap 呼び出し形を同じコミットで実際の引数に合わせて直す。fde の version は 3 ファイル lockstep で micro 上げる。`` (SPEC-2f05a105738e-R1-A4)
  5. `（非機能・観測できない）procfs を mount できない環境では preflight (a) が非 0 になり、evidence は exit 2（何も記録しない）になる。これは制限側への退行として受け入れ、この環境では再現できないので未検証として報告に残す。` (SPEC-2f05a105738e-R1-A5)
  6. `macOS（sandbox-exec）の経路は変えない。` (SPEC-2f05a105738e-R1-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test t20_nested_evidence_proc` (失敗確認 EV-1 / 合格確認 EV-2)
