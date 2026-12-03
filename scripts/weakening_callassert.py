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
        if _fb._FORBIDDEN_EDIT_RE.search(tb) or _fb._FORBIDDEN_EDIT_RE.search(ta):
            return False
        kb = _fb._check_macros(raw_b, masked_b, ob + 1, cb)
        ka = _fb._check_macros(raw_a, masked_a, oa + 1, ca)
        if kb is None or ka is None or kb - ka:
            return False
    return True
