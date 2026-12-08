"""Proven-safe shape (backlog 00c6b369): a file holding a `macro_rules!` test
template where ONLY non-test items changed.

`non_test_item_edit_is_safe` answers True only when, after removing from BOTH
sides the same kind of whole top-level declarations -- `use ...;` and
`mod name;` (optionally preceded by a lone `#[path = ".."]` attribute), nothing
else -- the remaining texts satisfy `weakening_callassert.outside_macro_edit_is_safe`:
macro_rules! definitions byte-identical, invocations of file-local macros not
removed, `#[test]`/`#[ignore]`/`#[should_panic]` counts equal, fn heads
identical, the text outside every fn body byte-identical (so any `const` /
`static` / type edit still blocks), and each changed fn body whitespace-only or
free of assert-family macros, assertion-style calls and attributes.

Refused (False, the caller keeps UNDETERMINED): a removed `use` / `mod` item that
is glob-importing, renames with `as`, mentions `macro`, or names an identifier
that is a file-local macro or an assert/panic-family macro (a shadowing import
could change what generated tests mean); any attribute other than `#[path]` on
such an item; an unparsable side. Not provable is never a pass.
"""

from __future__ import annotations

import re

import weakening_callassert
import weakening_macro_expand
import weakening_macro_fnbody as _fb

_DECL_HEAD_RE = re.compile(r"\A(?:pub(?:\s*\([^()]*\))?\s+)?(?:use\b|mod\s+[A-Za-z_]\w*\s*;)")
_PATH_ATTR_RE = re.compile(r"\A\s*#\s*\[\s*path\s*=\s*\]\s*\Z")
_CHECK_NAME_RE = re.compile(r"\A(?:debug_)?assert\w*\Z|\A(?:panic|unreachable|todo|unimplemented|matches)\Z")
_IDENT_RE = re.compile(r"[A-Za-z_]\w*")


def _reduce(raw: str, masked: str, macro_names: set):
    """`(raw', masked')` with the removable top-level declarations cut out, or
    None when the side cannot be read or a declaration is not provably inert."""
    spans = _fb._spans(masked, 0, len(masked))
    if spans is None:
        return None
    cuts = []
    for s, e in spans:
        rest = _fb._after_attrs(masked, s, e)
        if rest is None:
            return None
        if not _DECL_HEAD_RE.match(masked[rest:e]):
            continue
        attrs = masked[s:rest]
        if attrs.strip() and not _PATH_ATTR_RE.match(attrs):
            return None
        text = masked[rest:e]
        if "*" in text or re.search(r"\bas\b", text) or "macro" in raw[s:e]:
            return None
        if any(w in macro_names or _CHECK_NAME_RE.match(w) for w in _IDENT_RE.findall(text)):
            return None
        while e < len(masked) and masked[e].isspace() and raw[e].isspace():
            e += 1  # swallow the blank run after the item so cutting is layout-neutral
        cuts.append((s, e))
    out_r, out_m, prev = [], [], 0
    for s, e in cuts:
        out_r.append(raw[prev:s])
        out_m.append(masked[prev:s])
        prev = e
    out_r.append(raw[prev:])
    out_m.append(masked[prev:])
    return "".join(out_r), "".join(out_m)


# One scratch-root path literal (`"/private/tmp/.."` / `"/tmp/.."`) or one call
# `scratch::name("..")` into the shared scratch-root module: both read as the
# same placeholder, so swapping one for the other inside a fn body is not an edit.
_SCRATCH_LIT_RE = re.compile(r'"(?:/private)?/tmp/[^"\\\n]*"')
_SCRATCH_CALL_RE = re.compile(r'\bscratch::[A-Za-z_]\w*\(\s*"[^"\\\n]*"\s*\)')
_PLACEHOLDER = '"@P"'


def _scratch_normalised(raw: str, masked: str):
    """`(raw', masked')` with scratch-path literals / `scratch::f("..")` calls
    INSIDE fn bodies replaced by one placeholder (same replacement on both
    texts), or None when the fn bodies cannot be read. Text outside fn bodies
    is untouched, so a `const` path edit is still an edit."""
    fl: list = []
    if not _fb._fns(masked, 0, len(masked), (), fl):
        return None
    spans = sorted((o + 1, c) for _, o, c in fl)
    for k in range(len(spans) - 1):
        if spans[k][1] >= spans[k + 1][0]:
            return None  # nested/overlapping bodies: not reduced, stay strict
    for o, c in reversed(spans):
        seg_r, seg_m = raw[o:c], masked[o:c]
        hits = []
        for rx in (_SCRATCH_LIT_RE, _SCRATCH_CALL_RE):
            for m in rx.finditer(seg_r):
                # the literal must be a real string in code: blank under the mask
                lit = seg_r.find('"', m.start())
                lit_end = seg_r.rfind('"', m.start(), m.end()) + 1
                if seg_m[lit:lit_end].strip() == "" and seg_m[m.start():lit] == seg_r[m.start():lit]:
                    hits.append((m.start(), m.end()))
        hits.sort()
        if any(hits[k][1] > hits[k + 1][0] for k in range(len(hits) - 1)):
            return None
        for a, b in reversed(hits):
            seg_r = seg_r[:a] + _PLACEHOLDER + seg_r[b:]
            seg_m = seg_m[:a] + " " * len(_PLACEHOLDER) + seg_m[b:]
        raw = raw[:o] + seg_r + raw[c:]
        masked = masked[:o] + seg_m + masked[c:]
    return raw, masked


def non_test_item_edit_is_safe(raw_b: str, raw_a: str, masked_b: str, masked_a: str,
                               attr_res, arrays_ok: bool) -> bool:
    if len(raw_b) != len(masked_b) or len(raw_a) != len(masked_a):
        return False
    db = _fb._macro_defs(raw_b, masked_b)
    da = _fb._macro_defs(raw_a, masked_a)
    if db is None or da is None or not db[0]:
        return False
    names = db[1] | da[1]
    rb = _reduce(raw_b, masked_b, names)
    ra = _reduce(raw_a, masked_a, names)
    if rb is None or ra is None:
        return False
    nb = _scratch_normalised(*rb)
    na = _scratch_normalised(*ra)
    if nb is None or na is None:
        return False
    # a helper that a template / generated test reaches must not differ AFTER the
    # scratch-path placeholder normalisation (F3d: `expected()` literal edit)
    if weakening_macro_expand.changed_fn_hits_template(nb[0], na[0], nb[1], na[1]):
        return False
    return weakening_callassert.outside_macro_edit_is_safe(
        nb[0], na[0], nb[1], na[1], attr_res, arrays_ok)
