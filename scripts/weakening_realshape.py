"""A macro swap combined with the changes that ride along with it in practice.

`realshape_detail(raw_before, raw_after, mask, attr_res)` returns a finding
detail (kind `assertion-changed`, acknowledgeable) or None (the caller then
keeps its fail-closed Undetermined). It accepts, in this order:

* the plain swap (`weakening_macro_swap.macro_swap_detail`), unchanged; or
* the COMPOSITION of
  (1) whole lines ADDED to the after side that are exactly one lint-only
      `#[allow(lint, lint::path, ...)]` attribute (code state, nothing else on
      the line; in a pure-insert diff hunk; at item-attribute position only:
      never inside a `macro_rules!` definition, a file-local macro invocation
      or any `(` / `[` nesting; stripped before comparing). Any
      other attribute (`cfg`, `cfg_attr`, `ignore`, `should_panic`, `test`,
      `derive`, ...), a deleted or replaced line, or an allow that is not a
      pure insertion is NOT stripped and so leaves a difference -> None;
  (2) at least one validated invocation swap (`swap_plan`: templates raw
      identical, same non-zero #[test] count per swapped pair, only macro and
      test name differ, invocation total and order same);
  (3) with every invocation replaced by a fixed placeholder on both sides, the
      rest satisfies `weakening_reanchor_args.reanchor_args_detail` (fn bodies
      differ only in assert-family arguments, outside-body text identical up
      to whole-line comments), or -- when no assert argument changed -- the
      plain "everything else identical up to whole-line comments" check.

A NUL / \\x01 / \\x02 in either source gives None. Not shown: that the moved
tests or the re-anchored arguments still check what they did; that is what the
acknowledgement states.
"""

from __future__ import annotations

import difflib
import re

import weakening_macro_swap as _ms
import weakening_reanchor_args as _ra

_ALLOW_LINE_RE = re.compile(
    r"\A[ \t]*#\[allow\([ \t]*[a-z_][a-z0-9_]*(?:::[a-z_][a-z0-9_]*)*"
    r"(?:[ \t]*,[ \t]*[a-z_][a-z0-9_]*(?:::[a-z_][a-z0-9_]*)*)*[ \t]*,?[ \t]*\)\][ \t]*\n?\Z")
_PLACEHOLDER = "__swap_inv__!()"


def _paren_depth(masked: str) -> int:
    """Net `(` / `[` nesting of masked text (braces are not counted)."""
    return (masked.count("(") + masked.count("[")) - (masked.count(")") + masked.count("]"))


def _strip_added_allow(raw_b: str, raw_a: str, mask):
    """`(raw_a without the added allow-attribute lines, count)` or None."""
    la, lb = raw_a.splitlines(keepends=True), raw_b.splitlines(keepends=True)
    masked_a = mask(raw_a)
    ma = masked_a.splitlines(keepends=True)
    if len(ma) != len(la):
        return None
    # Item-attribute positions only: never inside a macro_rules! definition,
    # a file-local macro invocation, or any ( / [ nesting (a matcher, an
    # argument list) where a stripped line could hide a real change.
    db = _ms._fb._macro_defs(raw_a, masked_a)
    if db is None:
        return None
    blocked = []
    for m in _ms._fb._MACRO_DEF_RE.finditer(masked_a):
        close = _ms._fb._close(masked_a, m.end() - 1)
        if close is None:
            return None
        blocked.append((m.start(), close + 1))
    calls = _ms._calls(raw_a, masked_a, db[1])
    if calls is None:
        return None
    blocked.extend((s, e) for s, e, _n, _a in calls)
    starts, pos = [], 0
    for ln in la:
        starts.append(pos)
        pos += len(ln)
    drop = set()
    for tag, _i1, _i2, j1, j2 in difflib.SequenceMatcher(None, lb, la, autojunk=False).get_opcodes():
        if tag != "insert":
            continue
        for k in range(j1, j2):
            at = starts[k]
            if (_ALLOW_LINE_RE.match(la[k]) and ma[k] == la[k]
                    and not any(s <= at < e for s, e in blocked)
                    and _paren_depth(masked_a[:at]) == 0):
                drop.add(k)
    return "".join(ln for k, ln in enumerate(la) if k not in drop), len(drop)


def _neutral(raw: str, calls: list) -> str:
    out, prev = [], 0
    for s, e, _n, _a in calls:
        out.append(raw[prev:s])
        out.append(_PLACEHOLDER)
        prev = e
    out.append(raw[prev:])
    return "".join(out)


def realshape_detail(raw_b: str, raw_a: str, mask, attr_res):
    plain = _ms.macro_swap_detail(raw_b, raw_a, mask)
    if plain is not None:
        return plain
    stripped = _strip_added_allow(raw_b, raw_a, mask)
    if stripped is None:
        return None
    raw_a2, n_allow = stripped
    plan = _ms.swap_plan(raw_b, raw_a2, mask, check_outside=False)
    if plan is None:
        return None
    cb, ca, swapped = plan
    args = _ra.reanchor_args_detail(_neutral(raw_b, cb), _neutral(raw_a2, ca), mask, attr_res)
    if args is None and _ms.macro_swap_detail(raw_b, raw_a2, mask) is None:
        return None
    parts = [f"{swapped} invocation(s) re-pointed to another in-file macro_rules! template"]
    if n_allow:
        parts.append(f"{n_allow} lint-only #[allow(..)] attribute line(s) added")
    if args is not None:
        parts.append("assert-family arguments re-anchored in fn bodies")
    return ("; ".join(parts) + " (templates, generated #[test] count, invocation total "
            "and all other code identical)")
