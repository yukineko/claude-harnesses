"""Plain assertion-style CALLS in a file that also holds a `macro_rules!` test
template (backlog 8b420d33 / 0d4001e0, user-ruled 2026-12-04).

Used by `scripts/check-test-weakening.py` (`scan`). Two pieces:

* `call_losses(masked_before, raw_before, masked_after, raw_after)` -- the
  ordinary count findings only see `assert*!`-family MACROS, so a test helper
  call such as `check_control(...)` could be deleted from a surviving
  `#[test]` fn with no finding at all (fail-open). This returns the raw texts
  of assertion-style calls (`name(` where the name contains assert / check /
  expect / verify / ensure / require / must, macros excluded, `fn name(`
  definitions excluded) present in the base and missing (multiset) in the new
  file. A changed call counts as lost + new. A non-empty answer is reported by
  the gate as an ordinary, acknowledgeable `assertion-removed` finding. None
  means "could not read" (an unbalanced call): the caller must not treat that
  as "nothing lost".

* `fn_bodies_only_edit(...)` -- the generated-test concern behind the
  `macro_rules!` UNDETERMINED is that removed generated tests cannot be seen.
  It does not apply when every difference lies strictly inside fn bodies:
  this is True only when the `macro_rules!` definitions and the invocations of
  file-defined macros are identical, the `#[test]` / `#[ignore]` /
  `#[should_panic]` counts are equal, the fn heads are identical (same
  identities, same count), the text OUTSIDE every fn body is byte-identical,
  and each edited body is bracket-balanced as a whole on both sides, holds no
  attribute / `macro_rules` / `macro_use` / `return`, and keeps every
  assert-family macro invocation of its base body. (The existing hunk-wise
  shape in weakening_macro_fnbody rejects a call edit whose diff hunks split
  inside the call's parentheses; balance is judged here per whole body.)
  Anything unreadable answers False (not proven).
"""

from __future__ import annotations

import re
from collections import Counter

import weakening_macro_fnbody as _fb

_CALL_RE = re.compile(r"(?<![A-Za-z0-9_])([A-Za-z_][A-Za-z0-9_]*)\s*\(")
_ASSERTISH_RE = re.compile(r"assert|check|expect|verify|ensure|require|must", re.I)
_FN_KW_RE = re.compile(r"\bfn\s+\Z")


def _calls(raw: str, masked: str):
    out: Counter = Counter()
    for m in _CALL_RE.finditer(masked):
        if not _ASSERTISH_RE.search(m.group(1)):
            continue
        if _FN_KW_RE.search(masked[max(0, m.start() - 8):m.start()]):
            continue
        # a macro invocation `name!(` never matches `name(`; the `!` sits
        # between name and bracket, so it is excluded by construction
        close = _fb._close(masked, m.end() - 1)
        if close is None:
            return None
        out[" ".join(raw[m.start():close + 1].split())] += 1
    return out


def call_losses(raw_b: str, masked_b: str, raw_a: str, masked_a: str):
    """Sorted list of assertion-style call texts lost from base to new, or
    None when a side cannot be read."""
    if len(raw_b) != len(masked_b) or len(raw_a) != len(masked_a):
        return None
    cb, ca = _calls(raw_b, masked_b), _calls(raw_a, masked_a)
    if cb is None or ca is None:
        return None
    return sorted((cb - ca).elements())


def loss_detail(raw_b: str, masked_b: str, raw_a: str, masked_a: str, rep: str,
                undetermined):
    """Finding detail for lost calls, "" when none; raises `undetermined` when
    the calls cannot be compared (unreadable is not "nothing lost")."""
    lost = call_losses(raw_b, masked_b, raw_a, masked_a)
    if lost is None:
        raise undetermined(
            f"{rep}: assertion-style calls could not be compared in a file "
            "with a macro_rules! test template")
    if not lost:
        return ""
    return (f"assertion-style call(s) removed or changed: {lost[0]}"
            + (f" (+{len(lost) - 1} more)" if len(lost) > 1 else ""))


def _skeleton(raw: str, spans: list):
    parts, prev = [], 0
    for o, c in spans:
        parts.append(raw[prev:o + 1])
        prev = c
    parts.append(raw[prev:])
    return "".join(parts)


def fn_bodies_only_edit(raw_b: str, raw_a: str, masked_b: str, masked_a: str,
                        attr_res) -> bool:
    if len(masked_b) != len(raw_b) or len(masked_a) != len(raw_a):
        return False
    db = _fb._macro_defs(raw_b, masked_b)
    da = _fb._macro_defs(raw_a, masked_a)
    if db is None or da is None or db[0] != da[0]:
        return False
    names = db[1] | da[1]
    ib = _fb._invocations(raw_b, masked_b, names)
    ia = _fb._invocations(raw_a, masked_a, names)
    if ib is None or ia is None or ib != ia:
        return False
    for rx in attr_res:
        if len(rx.findall(masked_b)) != len(rx.findall(masked_a)):
            return False
    fb: list = []
    fa: list = []
    if not _fb._fns(masked_b, 0, len(masked_b), (), fb):
        return False
    if not _fb._fns(masked_a, 0, len(masked_a), (), fa):
        return False
    if len(fb) != len(fa) or [f[0] for f in fb] != [f[0] for f in fa]:
        return False
    sb = [(o, c) for _, o, c in fb]
    sa = [(o, c) for _, o, c in fa]
    for spans in (sb, sa):
        if any(spans[k][1] >= spans[k + 1][0] for k in range(len(spans) - 1)):
            return False
    # text outside every fn body: raw and masked byte-identical
    if (_skeleton(raw_b, sb) != _skeleton(raw_a, sa)
            or _skeleton(masked_b, sb) != _skeleton(masked_a, sa)):
        return False
    for (ob, cb), (oa, ca) in zip(sb, sa):
        if raw_b[ob + 1:cb] == raw_a[oa + 1:ca]:
            continue
        tb, ta = masked_b[ob + 1:cb], masked_a[oa + 1:ca]
        if not (_fb._balanced(tb) and _fb._balanced(ta)):
            return False
        # `return` stays forbidden in this path (the late-return rule,
        # weakening_macro_fnbody.return_edits_ok, is applied by fn_body_edit_is_safe
        # and outside_macro_edit_is_safe only).
        if (_fb._FORBIDDEN_EDIT_RE.search(tb) or _fb._FORBIDDEN_EDIT_RE.search(ta)
                or _fb._RETURN_RE.search(tb) or _fb._RETURN_RE.search(ta)):
            return False
        kb = _fb._check_macros(raw_b, masked_b, ob + 1, cb)
        ka = _fb._check_macros(raw_a, masked_a, oa + 1, ca)
        if kb is None or ka is None or kb - ka:
            return False
    return True


def generated_tests_unchanged(raw_b: str, raw_a: str, masked_b: str, masked_a: str) -> bool:
    """True only when the set of tests GENERATED by `macro_rules!` templates is
    proven not to shrink (2026-12-04 ruling: an edit outside the macros must not
    be UNDETERMINED just because the file holds a template): every
    `macro_rules!` definition is byte-identical (same texts, same order) and
    the multiset of file-local macro invocations of the base is contained in
    the new file's (invocations may be added, never removed or changed). The
    caller then judges the rest of the file by the ordinary non-macro count
    analysis -- this proves nothing about it. Unreadable input (length-changing
    mask, unparsable definition, unbalanced / non-delimited invocation) answers
    False, so the caller keeps UNDETERMINED. A text with NO `macro_rules!`
    definition also answers False (nothing proven; never vacuously True), and
    the caller additionally requires `whole` (same path, integration test file,
    test surface == whole file) so out-of-line `#[cfg(test)]` bodies are judged."""
    if len(masked_b) != len(raw_b) or len(masked_a) != len(raw_a):
        return False
    db = _fb._macro_defs(raw_b, masked_b)
    da = _fb._macro_defs(raw_a, masked_a)
    if db is None or da is None or db[0] != da[0]:
        return False
    if not db[0]:
        return False  # no template in this text: nothing proven (never vacuous)
    names = db[1] | da[1]
    ib = _fb._invocations(raw_b, masked_b, names)
    ia = _fb._invocations(raw_a, masked_a, names)
    if ib is None or ia is None:
        return False
    return not (Counter(ib) - Counter(ia))


def _ws_skeleton(raw: str, masked: str) -> str:
    """`raw` with every whitespace run between CODE tokens removed (one space is
    kept only between two word characters, so `a b` != `ab`). A run that holds a
    non-space raw char under a blanked mask (string / char literal, comment)
    keeps that literal span verbatim, so a whitespace change inside a literal
    is NOT whitespace-only."""
    out: list = []
    n, i = len(raw), 0
    while i < n:
        if not masked[i].isspace():
            out.append(raw[i])
            i += 1
            continue
        j = i
        while j < n and masked[j].isspace():
            j += 1
        seg = raw[i:j]
        if seg.strip():
            out.append(seg[len(seg) - len(seg.lstrip()):len(seg.rstrip())])
        else:
            prev = out[-1][-1:] if out else ""
            nxt = raw[j:j + 1]
            if (prev.isalnum() or prev == "_") and (nxt.isalnum() or nxt == "_"):
                out.append(" ")
        i = j
    return "".join(out)


_BODY_FORBIDDEN_RE = re.compile(r"#\s*!?\s*\[|\bmacro_rules\b|\bmacro_use\b")


def outside_macro_edit_is_safe(raw_b: str, raw_a: str, masked_b: str, masked_a: str,
                               attr_res, arrays_ok: bool) -> bool:
    """Proven-safe shape (2026-12-04): a file with `macro_rules!` templates whose
    generated tests are unchanged (`generated_tests_unchanged`), array literals
    preserved (`arrays_ok`), attribute counts equal, fn heads identical and in
    order, text OUTSIDE every fn body byte-identical, and every changed fn body
    either (a) whitespace-only (`_ws_skeleton` equal) or (b) the body of an
    attribute-free fn (so never a `#[test]`) holding no assert-family macro and
    no assertion-style call on either side, bracket-balanced, with no attribute
    / `macro_rules` / `macro_use`, and any hunk touching `return` passing
    `weakening_macro_fnbody.return_edits_ok`. Anything not proven answers False."""
    if not arrays_ok or not generated_tests_unchanged(raw_b, raw_a, masked_b, masked_a):
        return False
    for rx in attr_res:
        if len(rx.findall(masked_b)) != len(rx.findall(masked_a)):
            return False
    fb: list = []
    fa: list = []
    if not (_fb._fns(masked_b, 0, len(masked_b), (), fb)
            and _fb._fns(masked_a, 0, len(masked_a), (), fa)):
        return False
    if len(fb) != len(fa) or [f[0] for f in fb] != [f[0] for f in fa]:
        return False
    sb = [(o, c) for _, o, c in fb]
    sa = [(o, c) for _, o, c in fa]
    for spans in (sb, sa):
        if any(spans[k][1] >= spans[k + 1][0] for k in range(len(spans) - 1)):
            return False
    if (_skeleton(raw_b, sb) != _skeleton(raw_a, sa)
            or _skeleton(masked_b, sb) != _skeleton(masked_a, sa)):
        return False
    for (ident, _, _), (ob, cb), (oa, ca) in zip(fb, sb, sa):
        rb, ra = raw_b[ob + 1:cb], raw_a[oa + 1:ca]
        if rb == ra:
            continue
        tb, ta = masked_b[ob + 1:cb], masked_a[oa + 1:ca]
        if _ws_skeleton(rb, tb) == _ws_skeleton(ra, ta):
            continue
        if "#" in ident[-1] or not (_fb._balanced(tb) and _fb._balanced(ta)):
            return False
        if _BODY_FORBIDDEN_RE.search(tb) or _BODY_FORBIDDEN_RE.search(ta):
            return False
        if _fb._check_macros(rb, tb, 0, len(tb)) or _fb._check_macros(ra, ta, 0, len(ta)):
            return False
        kb, ka = _calls(rb, tb), _calls(ra, ta)
        if kb is None or ka is None or kb or ka:
            return False
        # an inserted/changed `return` must satisfy the late-return rule too
        if not _fb.return_edits_ok(rb, tb, ra, ta):
            return False
    return True
