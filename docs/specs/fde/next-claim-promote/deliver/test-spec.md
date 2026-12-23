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

- 対象リポジトリ: `session-c80e262a`
- 仕様 ID: `next-claim-promote`
- 仕様 fingerprint (sha256 の全 64 桁): `a6a7270043096ac3c7a039e36b69e8c89ddbdc17629f6ec45e13ea13fe79b842`
- 仕様の証跡 ID: SPEC-a6a727004309

## 3. 試験項目

### R1

- 要件文 (SPEC-a6a727004309-R1): `` `--id` なしの `backlog next --claim` は、want の昇格をバイナリ自身が行い、取り出し順を p0 → p1 → ready の want → p2 にする。昇格の判定は素の `backlog next` の先頭行ではなく、claim が実際に渡す候補で行う（claim の再検査で取り消し・スキップされた p0/p1 は判定に数えない）: 再検査を通った最初の候補が p0/p1 ならそれを claim し、p0/p1 でない（p2・優先度タグなし・候補なし）と確定したら、claim と同じ effective project の ready の want（project が空の want を含む。優先度・captured_at 昇順の先頭）を 1 件昇格してその task を claim する。例外: 回答済みで未消費の ask を持つ task は従来どおり最優先で返し、その呼び出しでは昇格しない（R4・A3）。`--tag T` 付きの claim では、昇格した task が絞り込みに一致しない（T を持たない）ので昇格しない（F9） ``
- 受入基準:
  1. `` `--tag fde` を付けた `backlog next --claim` で、tags に fde を持つ p2 issue と ready の want がある fixture では、want は昇格されず（status は ready のまま、tasks.toml に `want:` タグの task が増えない）、fde タグの p2 issue が claim される `` (SPEC-a6a727004309-R1-A1)
  2. ``p1 issue、`--weight 100` の p2 issue、ready の want がある fixture で、`backlog next --claim` は p1 issue を claim し、want は ready のまま`` (SPEC-a6a727004309-R1-A2)
  3. ``claim の再検査で repro が exit 0 になる（取り消される）p1 issue、p2 issue、ready の want がある fixture で、`backlog next --claim` は want の task を claim し、p2 issue は claim しない`` (SPEC-a6a727004309-R1-A3)
  4. ``別 project を指す ready の want が優先度の先頭にあり、現 project の ready の want と p2 issue がある fixture で、`backlog next --claim` は現 project の want の task を claim し、p2 issue も別 project の want も claim・昇格しない`` (SPEC-a6a727004309-R1-A4)
  5. ``p2 issue に大きな `--weight`（例 100）を付けた fixture でも、ready の want があれば `backlog next --claim` は want の task を claim する`` (SPEC-a6a727004309-R1-A5)
  6. ``linked worktree の fixture repo に p2 issue 1 件と ready の want 1 件があるとき、`backlog want promote --next` を呼ばずに `backlog next --claim` を実行すると exit 0 で、claim された task の tags に `want:<want id>` と `p1` が含まれる。p2 issue の lease は claim ledger に無く、`.backlog/wants.toml` の当該 want の status は `queued` になる`` (SPEC-a6a727004309-R1-A6)
  7. ``issue が無く ready の want が 1 件あるとき、`backlog next --claim` は `want:<want id>` タグの task を claim する`` (SPEC-a6a727004309-R1-A7)
  8. ``p1 issue 1 件と ready の want 1 件があるとき、`backlog next --claim` は p1 issue を claim する。want の status は `ready` のままで、tasks.toml に `want:` タグの task は増えない`` (SPEC-a6a727004309-R1-A8)
  9. ``p0 issue 1 件と ready の want 1 件があるとき、`backlog next --claim` は p0 issue を claim する。want の status は `ready` のままで、tasks.toml に `want:` タグの task は増えない`` (SPEC-a6a727004309-R1-A9)
  10. ``p2 issue が無く ready の want が 2 件あるとき、`backlog next --claim` 1 回で昇格するのは 1 件だけで、もう 1 件は `ready` のまま残る`` (SPEC-a6a727004309-R1-A10)
  11. ``ready の want が無く p2 issue が 1 件あるとき、`backlog next --claim` はその p2 issue を claim する`` (SPEC-a6a727004309-R1-A11)
  12. `` `.backlog/wants.toml` が存在しないとき、`backlog next --claim` は exit 0 で p2 issue を claim し、wants.toml を作成しない `` (SPEC-a6a727004309-R1-A12)
  13. ``昇格が起きた呼び出しでも起きなかった呼び出しでも、`backlog next --claim` の stdout 全体は claim した task の JSON 1 件 (または `no pending tasks`) としてそのまま読める。`want promote` の進行メッセージは stdout に混ざらない`` (SPEC-a6a727004309-R1-A13)
  14. ``p2 issue と ready の want がある fixture で `--claim` なしの `backlog next` を実行すると、wants.toml と tasks.toml は変化しない`` (SPEC-a6a727004309-R1-A14)
  15. ``p2 issue X と ready の want がある fixture で `backlog next --claim --id X` を実行すると X が claim され、want は `ready` のままになる (`--id` 経路は今回変更しない)`` (SPEC-a6a727004309-R1-A15)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p backlog --test next_claim_promote_r1_20261223` (失敗確認 EV-1 / 合格確認 EV-5)

### R2

- 要件文 (SPEC-a6a727004309-R2): ``wants の状態が判定できないとき、または必要な昇格に失敗したとき、`--id` なしの `backlog next --claim` は何も claim せず非 0 で終了する``
- 受入基準:
  1. `` `.backlog/wants.toml` が TOML として壊れている fixture では、p0 / p1 / p2 のどの issue があっても `backlog next --claim` は exit 非 0 で、claim ledger に lease が増えない。stderr に wants.toml が読めない (parse できない) 旨が出て、stdout に `no pending tasks` は出ない `` (SPEC-a6a727004309-R2-A1)
  2. ``p2 issue 1 件と、repro コマンドが exit 0 になる (`backlog add` が拒否する) ready の want 1 件があるとき、`backlog next --claim` は exit 非 0 で p2 issue の lease が作られない。want は `ready` のままで `last_error` が記録され、stderr に昇格失敗の理由が出る`` (SPEC-a6a727004309-R2-A2)
  3. ``p2 issue と ready の want がある状態で `wants.toml.lock` が他者に保持されているとき、`backlog next --claim` は exit 非 0 で何も claim しない`` (SPEC-a6a727004309-R2-A3)
  4. ``git の primary working tree の fixture で p2 issue と ready の want があるとき、`backlog next --claim` は exit 非 0 で何も claim せず、wants.toml と tasks.toml は変化しない`` (SPEC-a6a727004309-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p backlog --test next_claim_promote_r2_20261223` (失敗確認 EV-2 / 合格確認 EV-6)

### R3

- 要件文 (SPEC-a6a727004309-R3): ``手順書・仕様・コード内コメントを、順序の強制が `backlog next --claim` 自身で行われる実装に一致させる``
- 受入基準:
  1. ``crates/fde/skills/loop/SKILL.md に、`backlog next --claim` の直前に `backlog want promote --next` を実行することを必須とする指示が無い (現 172 行の置き換え)。`backlog next --claim` 自身が p0 → p1 → ready の want → p2 の順で昇格して claim することが書かれ、昇格できないときは非 0 で何も claim しないので盲目的に進めず報告することも書かれている`` (SPEC-a6a727004309-R3-A1)
  2. ``同 SKILL.md の 3-1a の「次のサイクルの `want promote --next` が task にする」が、次の `backlog next --claim` が昇格する旨に改められている`` (SPEC-a6a727004309-R3-A2)
  3. ``docs/specs/wants-list.md §8 の実現方法が `backlog next --claim` が機械的に行う旨に改められ、2026-12-23 のユーザー指示「これが機械的にfde loopで実施されないのが問題なので、まずそれをなおして。memoryに頼るとこういうことになる」が逐語で引用されている`` (SPEC-a6a727004309-R3-A3)
  4. ``docs/specs/wants-list.md §4 の `/fde:loop` 節に、driver が Step 3-1 の前に `backlog want promote --next` を足すという記述が残っていない`` (SPEC-a6a727004309-R3-A4)
  5. ``crates/backlog/src/main.rs の `Command::Next` のコメントが、`next --claim` が昇格時に tasks.toml と wants.toml を書くことと、その場合は primary working tree で拒否されることを記述しており、「`next --claim` does not write tasks.toml」という無条件の記述が残っていない`` (SPEC-a6a727004309-R3-A5)
  6. ``crates/backlog/skills/backlog/SKILL.md の `next --claim` の説明に、ready の want の自動昇格と、昇格で変わった store を linked worktree で commit することが書かれている`` (SPEC-a6a727004309-R3-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p backlog --test next_claim_promote_r3_docs_20261223` (失敗確認 EV-3 / 合格確認 EV-7)

### R4

- 要件文 (SPEC-a6a727004309-R4): ``昇格を組み込んでも、`backlog next --claim` の既存の claim 拒否条件と回答済み ask の優先は変わらない（回帰ガード: 実装前から成り立つ既存挙動なので RED を取れず、PASS で完了とする）``
- 受入基準:
  1. ``他セッションが `backlog lock acquire` を保持している状態で、p2 issue と ready の want がある `backlog next --claim` は exit 非 0 で何も claim せず、wants.toml と tasks.toml も変化しない`` (SPEC-a6a727004309-R4-A1)
  2. ``回答済みで未消費の ask を持つ task がある場合、`backlog next --claim` は ready の want があってもその task を先に返す`` (SPEC-a6a727004309-R4-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
