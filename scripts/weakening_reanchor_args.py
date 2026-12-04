"""Argument-only re-anchor of assert-family macros beside a `macro_rules!` template.

`reanchor_args_detail` returns a finding detail (for kind `assertion-changed`,
which is acknowledgeable) only for this proven shape, and None otherwise (the
caller then keeps its fail-closed Undetermined):

1. the ordered `macro_rules!` definitions (raw) are identical and non-empty;
   every invocation of a defined macro is identical (raw, count, order);
2. the `#[test]` / `#[ignore]` / `#[should_panic]` attribute counts are equal;
3. the fns (identity = parents + head incl. attributes, in order) are equal in
   number and identity, and the text OUTSIDE fn bodies is identical, raw and
   masked, once whole-line comments (`//`, `///`, `//!`, `/* */` lines) are
   dropped from both sides, whatever their number or length
   (`_comment_line_idx`: comment vs string
   is decided by the gate's mask, so a `//` line inside a multi-line string
   literal is still compared). Trailing comments after code and comments
   inside `macro_rules!` definitions are not ignored (-> None). A NUL
   character anywhere in either source gives None (NUL marks dropped lines);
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


def _comment_line_idx(raw: str, mask) -> set:
    """Indices of the WHOLE-LINE comment lines of `raw` (`//`, `///`, `//!`,
    `/* */` lines, and the lines inside a multi-line block comment).
    Comment-vs-string is decided by `mask` itself, never by scanning
    for `//`: the state at a line start is probed by inserting a marker there.
    `@\\n` survives only in CODE state; `*/@/*` survives only inside a block
    comment (in a string literal both are blanked, so a `//` line inside a
    multi-line string is kept verbatim). A code-state line is blanked only if
    it starts with `//` (then all of it is comment) or `/*`, and its masked
    text is empty; a `/*`-line or block-comment-state line is additionally
    kept when it holds a quote char (a string could follow the `*/`).
    Trailing comments after code are NOT blanked. `mask` may raise the gate's
    Undetermined; it propagates."""
    lines = raw.splitlines(keepends=True)
    cand = [i for i, ln in enumerate(lines) if ln.strip()]
    if not cand:
        return set()
    ml = mask(raw).splitlines(keepends=True)
    if len(ml) != len(lines):
        return set()  # unreadable shape: ignore no comment (fail-closed)

    def probe_states(idx: list, marker: str) -> dict:
        probe, marks = [], {}
        for i, ln in enumerate(lines):
            if i in idx:
                marks[i] = sum(len(p) for p in probe)
                probe.append(marker)
            probe.append(ln)
        masked = mask("".join(probe))
        return {i: masked[k] == "@" for i, k in marks.items()}

    code = probe_states(set(cand), "@\n")
    rest = {i for i in cand if not code[i]}
    block = probe_states(rest, "*/@/*") if rest else {}
    hit = set()
    for i in cand:
        ln, text = lines[i], lines[i].strip()
        if ml[i].strip():
            continue  # holds code
        quotes = '"' in ln or "'" in ln
        if code[i]:
            ok = text.startswith("//") or (text.startswith("/*") and not quotes)
        else:
            ok = block.get(i, False) and not quotes
        if ok:
            hit.add(i)
    return hit


def _fill_lines(text: str, idxs: set, fill: str) -> str:
    """`text` with the characters of the lines in `idxs` replaced by `fill`
    (newlines kept, length unchanged)."""
    lines = text.splitlines(keepends=True)
    return "".join("".join(ch if ch == "\n" else fill for ch in ln) if i in idxs else ln
                   for i, ln in enumerate(lines))


def _drop_filled_lines(text: str, fill: str) -> str:
    """Remove the lines made only of `fill` (the comment lines marked by
    `_fill_lines`); every other line, blank or not, is kept."""
    return "\n".join(ln for ln in text.split("\n") if not (ln and set(ln) == {fill}))


def reanchor_args_detail(raw_b: str, raw_a: str, mask, attr_res):
    """`mask(text)` is the gate's `_mask_noncode` bound to the path."""
    if "\0" in raw_b or "\0" in raw_a:
        return None  # NUL marks dropped comment lines below; a source NUL is unjudgeable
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
    ib_, ia_ = _comment_line_idx(raw_b, mask), _comment_line_idx(raw_a, mask)
    nc_b, nc_a = _fill_lines(raw_b, ib_, " "), _fill_lines(raw_a, ia_, " ")
    # outside-body text: comment lines (any number, any length) are dropped
    # from both the raw and the masked skeleton; everything else must match
    def outside(text: str, idxs: set, spans: list) -> str:
        return _drop_filled_lines(_ca._skeleton(_fill_lines(text, idxs, "\0"), spans), "\0")
    if (outside(raw_b, ib_, sb) != outside(raw_a, ia_, sa)
            or outside(masked_b, ib_, sb) != outside(masked_a, ia_, sa)):
        return None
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
