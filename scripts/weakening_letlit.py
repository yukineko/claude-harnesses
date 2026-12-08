"""`let x = <call>` -> `let x = <call-free literal>` inside a fn body that asserts
on `x` (issue #2088).

The count-based findings only see assert-family macro counts, so rewriting the
binding an assert reads into a literal keeps every count and turns the assert
into a tautology. `let_literal_findings` returns one detail string per fn whose
same-named `let` binding lost its call/macro initializer to a call-free one
while the body still asserts. Not provable as non-weakening, so the caller
reports it as an ordinary, acknowledgeable `assertion-changed` finding.
Unparseable sides return [] (the other checks keep their own verdicts).
"""

from __future__ import annotations

import re
from collections import Counter

import weakening_macro_fnbody as _fb

_LET_RE = re.compile(r"\blet\s+(?:mut\s+)?([A-Za-z_]\w*)\s*(?::[^=;]*)?=(?!=)\s*([^;]*);")
_ASSERT_RE = re.compile(r"\bassert\w*\s*!")


def _fn_table(masked: str):
    found: list = []
    if not _fb._fns(masked, 0, len(masked), (), found):
        return None
    seen: Counter = Counter()
    table = {}
    for ident, o, c in found:
        table[(ident, seen[ident])] = (o, c)
        seen[ident] += 1
    return table


def _lets(body: str) -> dict:
    out: dict = {}
    for m in _LET_RE.finditer(body):
        out.setdefault(m.group(1), (m.group(2), m.end()))
    return out


def let_literal_findings(raw_b: str, masked_b: str, raw_a: str, masked_a: str) -> list:
    if len(raw_b) != len(masked_b) or len(raw_a) != len(masked_a):
        return []
    tb, ta = _fn_table(masked_b), _fn_table(masked_a)
    if tb is None or ta is None:
        return []
    out = []
    for key, (ob, cb) in tb.items():
        if key not in ta:
            continue
        oa, ca = ta[key]
        if raw_b[ob + 1:cb] == raw_a[oa + 1:ca]:
            continue
        bb, ba = masked_b[ob + 1:cb], masked_a[oa + 1:ca]
        if not _ASSERT_RE.search(ba):
            continue
        lb, la = _lets(bb), _lets(ba)
        for name, (expr_b, _) in lb.items():
            if name not in la:
                continue
            expr_a, end_a = la[name]
            if ("(" in expr_b or "!" in expr_b) and "(" not in expr_a and "!" not in expr_a:
                if re.search(r"\b" + re.escape(name) + r"\b", ba[end_a:]):
                    out.append(f"fn {key[0][-1]}: `let {name}` initializer lost its call "
                               "and became call-free while the body still asserts "
                               "(possible tautology)")
    return out


def with_findings(found: list, rep: str, old, new, before_src: str, after_src: str,
                  mask, kind: str, is_py) -> list:
    """`found` plus one ackable `kind` finding when `let_literal_findings` hits a
    Rust test file that exists on both sides; `found` unchanged otherwise."""
    if not (before_src and after_src and rep.endswith(".rs")) or is_py(old) or is_py(new):
        return found
    ll = let_literal_findings(before_src, mask(before_src, rep), after_src, mask(after_src, rep))
    if not ll or (rep, kind) in {(p, k) for p, k, _ in found}:
        return found
    return found + [(rep, kind, ll[0] + (f" (+{len(ll) - 1} more)" if len(ll) > 1 else ""))]
