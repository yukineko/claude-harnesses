# next-claim-promote — p0 → p1 → want → p2 の順序を `backlog next --claim` で機械的に強制する

## 背景（ユーザー指示 2026-12-23、逐語）

「これが機械的にfde loopで実施されないのが問題なので、まずそれをなおして。memoryに頼るとこういうことになる」

順序の裁定は docs/specs/wants-list.md:201-202 に逐語で記録済み:

> 1. 順序: 「p0,p1,want-list,p2にしたい」（同日、先の「issue を先」を上書き）。§3 の順序は
>    **p0 issue → p1 issue → `ready` の want → p2 issue** に改める。

しかし実現方法は LLM（driver）の手順に依存している。docs/specs/wants-list.md:203-205:

> 実現方法（2026-12-22 AI 判断・D 記録。テストで測れない設計判断なので事後レビュー対象）: driver は 1 cycle の
> 先頭で `backlog next` を覗き、返る issue が **p0 / p1 なら want を promote しない**。p2 か空のときだけ
> `backlog want promote --next` で ready の want を 1 件 issue キューへ送り、

crates/fde/skills/loop/SKILL.md:172:

> - wants list（docs/specs/wants-list.md §3 / §8。順序は p0 → p1 → ready の want → p2）: `backlog next --claim` の**直前**に毎サイクル `backlog want promote --next` を実行する。

`backlog next --claim` 自身（crates/backlog/src/main.rs:1063 `Command::Next`）は wants を一切見ない。
LLM が `backlog want promote --next` を呼び忘れると、ready の want があっても p2 issue が claim される。

既存の判定ロジックは crates/backlog/src/wants.rs:701-702 にある:

> /// May a want be promoted now? True when `backlog next` is empty or p2.
> fn next_allows_promote(project: &str) -> Result<bool, String> {

crates/backlog/src/wants.rs:731-732:

> /// `want promote --next`: one ready want, only if `backlog next` is p2/empty.
> pub fn promote_next(tasks_path: &Path) -> i32 {

## R1 — `backlog next --claim`（`--id` なし）が want の昇格を自分で行う

`backlog next --claim` を `--id` なしで呼ぶと、claim の前に `want promote --next` と同じ判定と昇格を
バイナリ自身が行う。ready の want があり、昇格前の `backlog next` が返す issue が p2 か空なら、want を 1 件
昇格（p1 タグ・tier 内で最大の weight の task として積み、want を queued にする）してから claim する。
LLM が `backlog want promote --next` を呼ばなくても、取り出し順は p0 → p1 → ready の want → p2 になる。

受け入れ条件（linked worktree の fixture repo で観測する）:
- p2 issue が 1 件と ready の want が 1 件あるとき、`backlog want promote --next` を呼ばずに `backlog next --claim` を
  実行すると、claim された task の tags に `want:<want id>` が含まれ、p2 issue は claim されない（lease が無い）。
  `.backlog/wants.toml` の当該 want は status が queued になる。
- issue が無く ready の want が 1 件あるとき、`backlog next --claim` は `want:<want id>` タグの task を claim する。
- p1 issue が 1 件と ready の want が 1 件あるとき、`backlog next --claim` は p1 issue を claim し、want は ready のまま
  （tags に `want:` を持つ task が tasks.toml に増えない）。
- p0 issue が 1 件と ready の want が 1 件あるときも同様に p0 issue が claim され、want は ready のまま。
- ready の want が無く p2 issue が 1 件あるとき、`backlog next --claim` は従来どおり p2 issue を claim する。
- `.backlog/wants.toml` が存在しないとき、`backlog next --claim` は従来どおり動く（want なしとして扱う）。

## R2 — 判定不能・昇格失敗のときは何も claim しない（制限側。CLAUDE.md §3）

受け入れ条件:
- `.backlog/wants.toml` が TOML として壊れているとき、`backlog next --claim` は exit 非 0 で、claim ledger に
  lease が追加されない（どの task も claim されない）。stderr に wants が読めない旨が出る。
- 昇格が必要な状況（p2 か空 + ready の want）で昇格が失敗した（`want promote` 相当が非 0）とき、
  `backlog next --claim` は exit 非 0 で、p2 issue を claim しない。

## R3 — 手順書と仕様が実装と一致する（LLM の手順に依存しない旨）

受け入れ条件:
- crates/fde/skills/loop/SKILL.md は、`backlog next --claim` の直前に `backlog want promote --next` を実行することを
  必須手順として指示しない。代わりに、`backlog next --claim` 自身が p0 → p1 → ready の want → p2 の順で昇格・claim する
  ことを書く。
- docs/specs/wants-list.md §8 の実現方法の記述が「driver が覗く」ではなく、`backlog next --claim` が機械的に行う旨に
  改められている（2026-12-23 のユーザー指示を逐語で引用する）。

## 対象外（今回やらない。backlog に記録する）

- `backlog next --claim --id X`（`fde intake --task X` が使う経路）で、順序より下位の task X を指名して claim できる穴。
  人間が特定課題を指名する用途と衝突するので、塞ぐかどうかは別途裁定が要る。
