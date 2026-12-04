"""Argument-only re-anchor of assert-family macros beside a `macro_rules!` template.

`reanchor_args_detail` returns a finding detail (for kind `assertion-changed`,
which is acknowledgeable) only for this proven shape, and None otherwise (the
caller then keeps its fail-closed Undetermined):

1. the ordered `macro_rules!` definitions (raw) are identical and non-empty;
   every invocation of a defined macro is identical (raw, count, order);
2. the `#[test]` / `#[ignore]` / `#[should_panic]` attribute counts are equal;
3. the fns (identity = parents + head incl. attributes, in order) are equal in
   number and identity, and everything OUTSIDE fn bodies is byte-identical, raw
   and masked;
4. in every fn whose body text differs: the sequence of assert-family
   invocations (`assert*!` / `debug_assert*!`, outermost only) has the same
   macro names in the same order and count; with each such invocation cut out,
   the rest of the body is identical raw (whole-line `//` comment lines that
   start in code state, and whitespace, ignored; a `//` line inside a
   multi-line string literal is NOT ignored) and masked; and the changed
   invocations' masked texts hold no `return`, `?`, attribute, `macro_rules`
   or `macro_use`. This does NOT rule out other ways a changed argument can
   leave the test early (`continue` / `break` in a block argument,
   `std::process::exit`, a called fn that panics or diverges): the shape is
   ackable (`assertion-changed`), not proven safe, so a human acknowledges it.
   The rule applies to EVERY fn whose body differs, `#[test]` or helper alike;
5. at least one assert invocation's raw text actually differs.

Only the ARGUMENTS of assertions change: an assert deleted/added, any other
statement edited, or a fn head touched is not this shape.
"""

from __future__ import annotations

import re

import weakening_callassert as _ca
import weakening_macro_fnbody as _fb

_ASSERT_NAME_RE = re.compile(r"(?:debug_)?assert")
_QUESTION_RE = re.compile(r"\?")
_SPACE_RE = re.compile(r"\s+")


def _cut(raw: str, masked: str, o: int, c: int):
    """`(skeleton_raw, masked_skeleton, [(name, raw_text)])` of the body
    `(o, c)` with each outermost assert-family invocation cut out, or None."""
    raw_parts, masked_parts, calls = [], [], []
    pos = o + 1
    for m in _fb._CHECK_MACRO_RE.finditer(masked, o + 1, c):
        if m.start() < pos or not _ASSERT_NAME_RE.match(m.group(1)):
            continue
        close = _fb._close(masked, m.end() - 1)
        if close is None or close >= c:
            return None
        raw_parts.append(raw[pos:m.start()])
        masked_parts.append(masked[pos:m.start()])
        marker = m.group(1) + "!"
        raw_parts.append(marker)
        masked_parts.append(marker)
        calls.append((m.group(1), raw[m.start():close + 1], masked[m.start():close + 1]))
        pos = close + 1
    raw_parts.append(raw[pos:c])
    masked_parts.append(masked[pos:c])
    return "".join(raw_parts), "".join(masked_parts), calls


def _norm(text: str) -> str:
    return _SPACE_RE.sub(" ", text).strip()


def _blank_comment_lines(raw: str, mask):
    """`raw` with every whole-line `//` comment line blanked to spaces (same
    length). A line counts as a comment only when it STARTS in code state -- a
    probe `@` inserted at its start survives `mask`; inside a (multi-line)
    string literal or block comment the probe is blanked, so such a line is
    kept verbatim. `mask` may raise the gate's Undetermined; it propagates."""
    lines = raw.splitlines(keepends=True)
    cand = [i for i, ln in enumerate(lines) if ln.lstrip().startswith("//")]
    if not cand:
        return raw
    probe, marks = [], []
    for i, ln in enumerate(lines):
        if i in cand:
            marks.append((i, sum(len(p) for p in probe)))
            probe.append("@\n")
        probe.append(ln)
    masked = mask("".join(probe))
    out = list(lines)
    for i, k in marks:
        if masked[k] == "@":
            out[i] = "".join(ch if ch == "\n" else " " for ch in lines[i])
    return "".join(out)


def reanchor_args_detail(raw_b: str, raw_a: str, mask, attr_res):
    """`mask(text)` is the gate's `_mask_noncode` bound to the path."""
    masked_b, masked_a = mask(raw_b), mask(raw_a)
    if len(masked_b) != len(raw_b) or len(masked_a) != len(raw_a):
        return None
    db = _fb._macro_defs(raw_b, masked_b)
    da = _fb._macro_defs(raw_a, masked_a)
    if db is None or da is None or db[0] != da[0] or not db[0]:
        return None
    names = db[1] | da[1]
    ib = _fb._invocations(raw_b, masked_b, names)
    ia = _fb._invocations(raw_a, masked_a, names)
    if ib is None or ia is None or ib != ia:
        return None
    for rx in attr_res:
        if len(rx.findall(masked_b)) != len(rx.findall(masked_a)):
            return None
    fb: list = []
    fa: list = []
    if not _fb._fns(masked_b, 0, len(masked_b), (), fb):
        return None
    if not _fb._fns(masked_a, 0, len(masked_a), (), fa):
        return None
    if len(fb) != len(fa) or [f[0] for f in fb] != [f[0] for f in fa]:
        return None
    sb = [(o, c) for _, o, c in fb]
    sa = [(o, c) for _, o, c in fa]
    for spans in (sb, sa):
        if any(spans[k][1] >= spans[k + 1][0] for k in range(len(spans) - 1)):
            return None
    if (_ca._skeleton(raw_b, sb) != _ca._skeleton(raw_a, sa)
            or _ca._skeleton(masked_b, sb) != _ca._skeleton(masked_a, sa)):
        return None
    nc_b, nc_a = _blank_comment_lines(raw_b, mask), _blank_comment_lines(raw_a, mask)
    changed = 0
    for (ob, cb), (oa, ca) in zip(sb, sa):
        if raw_b[ob + 1:cb] == raw_a[oa + 1:ca]:
            continue
        xb = _cut(nc_b, masked_b, ob, cb)
        xa = _cut(nc_a, masked_a, oa, ca)
        if xb is None or xa is None:
            return None
        rb, mb, callsb = xb
        ra, ma, callsa = xa
        if [n for n, _, _ in callsb] != [n for n, _, _ in callsa]:
            return None
        if _norm(rb) != _norm(ra) or _norm(mb) != _norm(ma):
            return None
        for (_, tb, mtb), (_, ta, mta) in zip(callsb, callsa):
            if tb == ta:
                continue
            for t in (mtb, mta):
                if (_fb._FORBIDDEN_EDIT_RE.search(t) or _fb._RETURN_RE.search(t)
                        or _QUESTION_RE.search(t)):
                    return None
            changed += 1
    if not changed:
        return None
    return (f"{changed} assert-family macro invocation(s) changed arguments only in fn bodies (any fn, test or helper) "
            "(count, order, templates, invocations and all other code identical)")
