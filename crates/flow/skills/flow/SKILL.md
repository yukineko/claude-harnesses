---
name: flow
description: この skill は `/fde:loop` に置き換えられた（superseded）。`/flow` は shim であり、ループ本体は持たない。ユーザーが明示的に `/flow` と起動したときだけ、`/fde:loop` を使うよう案内する。
argument-hint: "[任意: 直接の課題文。そのまま /fde:loop に渡す]"
---

# /flow は /fde:loop に置き換えられた

`/flow` のループは **`/fde:loop`** に移った（`docs/DESIGN-fde-stage3-flow-integration.md` の D-8 / D-10）。
同じループを、fde の intake → evidence（委任批准 → RED → fix → GREEN → `fde report` 0）→ `fde intake done` の流れで回す。
Stop hook も fde の `fde stop-gate` が引き継いだので、flow 側の Stop hook は無い。

## すること

- ユーザーが `/flow` と起動したら、**`/fde:loop` を起動する**。引数（課題文）があればそのまま渡す。
- `/fde:loop` が使えない環境（fde plugin 未導入）では、その旨を報告して止まる。この shim にループを実装し直さない。

## 自分から提案しない

この skill も、ユーザーが明示的に起動したときだけ働く。こちらから `/flow` や `/fde:loop` を提案しない。
