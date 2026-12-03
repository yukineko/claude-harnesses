"""Array-literal and row-repetition shapes for `scripts/check-test-weakening.py`.

Split out of check-test-weakening.py only to keep that file under the
file-growth cap. Like weakening_macro_resolve.py, the gate passes its own
module namespace in as `gate`, so this module uses exactly the gate's
`Undetermined`, `_mask_noncode` and `TEST_ATTR_RE`. The gate keeps thin
wrappers with the original signatures, so every name stays reachable from it.
"""
from __future__ import annotations

import difflib
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import weakening_macro as _wm  # noqa: E402


# Inserted code may not contain a (shadowing) template, a macro leaking out of
# a module, or an inner attribute `#![...]` (applies to the whole file/module);
# nor, at its own top level, a macro invocation (`name!`, not `!=`).
_INSERT_FORBIDDEN_RE = re.compile(r"\bmacro_rules\b|\bmacro_use\b|#[ \t\n]*!")
_ITEM_MACRO_RE = re.compile(r"\b[A-Za-z_][A-Za-z0-9_]*[ \t\n]*!(?!=)")


def _inserted_block_is_safe(ma: list, j1: int, j2: int) -> bool:
    """True only when the inserted MASKED after-lines `ma[j1:j2]` are whole
    top-level items that cannot touch an existing test: the block starts at
    bracket depth 0 over `{}[]()` (outside every `macro_rules!` template body,
    whatever its delimiter, and every fn/mod body); is balanced on its own
    (cannot wrap existing lines, e.g. `fn dead() {` ... `}` around
    invocations); follows and ends at an item boundary (`}`/`;`), so it splits
    no item and leaves no dangling `#[cfg(any())]` on the next invocation; and
    has none of `_INSERT_FORBIDDEN_RE` nor a top-level macro invocation, which
    could redefine the template so later invocations expand to nothing."""
    prev = [ln for ln in ma[:j1] if ln.strip()]
    if prev and not prev[-1].rstrip().endswith(("}", ";")):
        return False
    depth, top = 0, []
    for ch in "".join(ma[:j1]):
        depth += (ch in "{[(") - (ch in "}])")
    if depth != 0:
        return False
    block = "".join(ma[j1:j2])
    for ch in block:
        depth += (ch in "{[(") - (ch in "}])")
        if depth < 0:
            return False
        top.append(ch if depth == 0 and ch not in "}])" else " ")
    last = [ln for ln in ma[j1:j2] if ln.strip()]
    return (
        depth == 0
        and not _INSERT_FORBIDDEN_RE.search(block)
        and not _ITEM_MACRO_RE.search("".join(top))
        and not (last and not last[-1].rstrip().endswith(("}", ";")))
    )


class _Bail(Exception):
    """Internal: a source could not be read exactly; the caller answers
    'not proven safe' (fail closed)."""


def _string_literals(src: str, mask: str):
    """`[(raw_literal_text, innermost_open_bracket_or_'')]` for every string
    literal of `src` (`mask` = `_mask_noncode(src)`, same length). Raises
    `_Bail` on any blanked region it cannot classify."""
    out, stack, i, n = [], [], 0, len(src)
    while i < n:
        c = mask[i]
        if c in "([{":
            stack.append(c)
            i += 1
        elif c in ")]}":
            if stack:
                stack.pop()
            i += 1
        elif c == " " and not src[i].isspace():
            ch = src[i]
            if ch == '"':
                j = i + 1
                while j < n and src[j] != '"':
                    j += 2 if src[j] == "\\" else 1
                if j >= n:
                    raise _Bail("unterminated string")
                out.append((src[i:j + 1], stack[-1] if stack else ""))
                i = j + 1
            elif ch == "r":
                j = i + 1
                while j < n and src[j] == "#":
                    j += 1
                close = '"' + "#" * (j - i - 1)
                end = src.find(close, j + 1) if j < n and src[j] == '"' else -1
                if end == -1:
                    raise _Bail("unterminated raw string")
                out.append((src[i:end + len(close)], stack[-1] if stack else ""))
                i = end + len(close)
            elif src.startswith("//", i):
                nl = src.find("\n", i)
                i = n if nl == -1 else nl
            elif src.startswith("/*", i):
                j, nest = i + 2, 1
                while j < n and nest > 0:
                    if src.startswith("/*", j):
                        nest += 1
                        j += 2
                    elif src.startswith("*/", j):
                        nest -= 1
                        j += 2
                    else:
                        j += 1
                if nest > 0:
                    raise _Bail("unterminated comment")
                i = j
            elif ch == "'":
                if i + 1 < n and src[i + 1] == "\\":
                    j = src.find("'", i + 3)
                else:
                    j = i + 2
                if j == -1 or j >= n or src[j] != "'":
                    raise _Bail("char literal")
                i = j + 1
            else:
                raise _Bail("unclassified blanked region")
        else:
            i += 1
    return out


def array_literals_preserved(gate, before_src: str, after_src: str, rep: str) -> bool:
    """Backlog 672c330b: a string literal that sat directly inside a `[...]`
    (a command/case array) in the base must still occur somewhere in the new
    file, at least as often. An entry dropped from the array of a surviving
    `#[test]` and asserted nowhere else is a silently removed case. Anything
    unreadable answers False (not proven)."""
    try:
        mb, ma = gate._mask_noncode(before_src, rep), gate._mask_noncode(after_src, rep)
        if len(mb) != len(before_src) or len(ma) != len(after_src):
            return False
        lb, la = _string_literals(before_src, mb), _string_literals(after_src, ma)
    except (_Bail, gate.Undetermined):
        return False
    have = {}
    for lit, _top in la:
        have[lit] = have.get(lit, 0) + 1
    need = {}
    for lit, top in lb:
        if top == "[":
            need[lit] = need.get(lit, 0) + 1
    return all(have.get(lit, 0) >= cnt for lit, cnt in need.items())


_REP_MATCHER_RE = re.compile(
    r"\s*\$\s*\(\s*\$\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*ident\s*:"
    r"(?:[^;()\[\]{}$]|\$\s*[A-Za-z_][A-Za-z0-9_]*\s*:\s*[A-Za-z_][A-Za-z0-9_]*)*"
    r";\s*\)\s*\*\s*\Z"
)


def _rep_templates(gate, mask: str):
    """`({name: (start, end)} of every macro_rules!, set of names that are a
    single-arm row-repetition test template)`, or None when a name repeats or
    a definition does not balance. A row-repetition template is exactly
    `($($n:ident: <fragments> ;)*) => { $( #[test] fn $n() {..} )* }`."""
    defs, good = {}, set()
    for m in _wm._MACRO_DEF_RE.finditer(mask):
        oc = _wm._close(mask, m.end() - 1)
        if oc is None or m.group(1) in defs:
            return None
        defs[m.group(1)] = (m.start(), oc + 1)
        inner = mask[m.end():oc]
        a = _wm._ARM_RE.match(inner)
        mc = _wm._close(inner, a.end() - 1) if a else None
        arrow = _wm._ARROW_RE.match(inner, mc + 1) if mc is not None else None
        bc = _wm._close(inner, arrow.end() - 1) if arrow else None
        if bc is None or not _wm._ARM_END_RE.match(inner, bc + 1):
            continue
        mm = _REP_MATCHER_RE.match(inner[a.end():mc] + "")
        body = inner[arrow.end():bc]
        g = re.match(r"\s*\$\s*\(", body)
        gc = _wm._close(body, g.end() - 1) if g else None
        if not mm or gc is None or not re.fullmatch(r"\s*\*\s*;?\s*", body[gc + 1:]):
            continue
        group = body[g.end():gc]
        if (len(gate.TEST_ATTR_RE.findall(group)) == 1
                and _wm._FN_META_RE.findall(group) == [mm.group(1)]
                and not re.search(r"\$\s*\(", group)):
            good.add(m.group(1))
    return defs, good


def _depth0(mask: str, idx: int) -> bool:
    depth = 0
    for c in mask[:idx]:
        depth += (c in "([{") - (c in ")]}")
    return depth == 0


def repetition_row_edit_is_safe(gate, before_src: str, after_src: str, rep: str) -> bool:
    """Backlog 04c3b2fb: the one shape of a row-repetition test template
    (`pins! { name: cmd => want; ... }`) proven safe: rows are removed ONLY
    where an explicit top-level `#[test] fn <same name>() {..}` is added for
    each removed row; kept rows are byte-identical, other rows may be added,
    and the rest of the file (template definitions, every other item) is
    byte-identical once invocation bodies and those explicit fns are cut out.
    Anything else -- a removed row without a same-name replacement, a rename,
    an unreadable file -- answers False and stays Undetermined."""
    try:
        mb, ma = gate._mask_noncode(before_src, rep), gate._mask_noncode(after_src, rep)
    except gate.Undetermined:
        return False
    if len(mb) != len(before_src) or len(ma) != len(after_src):
        return False
    tb, ta = _rep_templates(gate, mb), _rep_templates(gate, ma)
    if tb is None or ta is None or not tb[1]:
        return False
    if {n: before_src[s:e] for n, (s, e) in tb[0].items()} != {
            n: after_src[s:e] for n, (s, e) in ta[0].items()} or tb[1] != ta[1]:
        return False

    def invocations(src, mask, defs, name):
        rx = re.compile(r"(?<![A-Za-z0-9_$])" + re.escape(name) + r"\s*!\s*[({\[]")
        found = []
        for m in rx.finditer(mask):
            if any(s <= m.start() < e for s, e in defs.values()) or not _depth0(mask, m.start()):
                raise _Bail("invocation not at top level")
            oc = _wm._close(mask, m.end() - 1)
            if oc is None:
                raise _Bail("unbalanced invocation")
            rows, start, depth = [], m.end(), 0
            for k in range(m.end(), oc):
                c = mask[k]
                depth += (c in "([{") - (c in ")]}")
                if c == ";" and depth == 0:
                    rows.append((start, k))
                    start = k + 1
            if mask[start:oc].strip():
                raise _Bail("row without terminator")
            named = []
            for a, b in rows:
                nm = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*:(?!:)", mask[a:b])
                if not nm:
                    raise _Bail("row name")
                named.append((nm.group(1), src[a:b + 1]))
            if len({n for n, _ in named}) != len(named):
                raise _Bail("duplicate row name")
            found.append((m.start(), oc + 1, m.end(), oc, named))
        return found

    try:
        spans_b, spans_a, removed = [], [], set()
        for name in sorted(tb[1]):
            ib = invocations(before_src, mb, tb[0], name)
            ia = invocations(after_src, ma, ta[0], name)
            if len(ib) != len(ia):
                return False
            for x, y in zip(ib, ia):
                rb, ra = dict(x[4]), dict(y[4])
                if any(ra[n] != rb[n] for n in rb if n in ra):
                    return False
                removed |= set(rb) - set(ra)
                spans_b.append((x[0], x[1], "@INV@"))
                spans_a.append((y[0], y[1], "@INV@"))
        for n in sorted(removed):
            if re.search(r"\bfn\s+" + re.escape(n) + r"\b", mb):
                return False
            hits = list(re.finditer(
                r"#\s*\[\s*test\s*\]\s*fn\s+" + re.escape(n) + r"\s*\(", ma))
            if len(hits) != 1 or len(re.findall(r"\bfn\s+" + re.escape(n) + r"\b", ma)) != 1:
                return False
            h = hits[0]
            pc = _wm._close(ma, h.end() - 1)
            sig = re.compile(r"\s*\{").match(ma, pc + 1) if pc is not None else None
            bc = _wm._close(ma, sig.end() - 1) if sig else None
            if bc is None or not _depth0(ma, h.start()):
                return False
            e = bc + 1
            while e < len(after_src) and after_src[e].isspace():
                e += 1
            spans_a.append((h.start(), e, ""))
    except _Bail:
        return False

    def skeleton(src, spans):
        out, pos = [], 0
        for s, e, rep_txt in sorted(spans):
            if s < pos:
                raise _Bail("overlap")
            out.append(src[pos:s])
            out.append(rep_txt)
            pos = e
        out.append(src[pos:])
        return "".join(out).rstrip()

    try:
        sb, sa = skeleton(before_src, spans_b), skeleton(after_src, spans_a)
    except _Bail:
        return False
    if sb == sa:
        return True
    # The only tolerated residue: ONE contiguous block present only in the
    # after skeleton, made solely of `//` comment lines and blank lines (the
    # explanation written next to the re-anchored fn). Any deletion, replace,
    # code line or second block stays unsafe (fail closed).
    lb = [x.rstrip() for x in sb.splitlines()]
    la = [x.rstrip() for x in sa.splitlines()]
    ops = [o for o in difflib.SequenceMatcher(None, lb, la, autojunk=False)
           .get_opcodes() if o[0] != "equal"]
    if len(ops) != 1 or ops[0][0] != "insert":
        return False
    return all(not x.strip() or x.lstrip().startswith("//")
               for x in la[ops[0][3]:ops[0][4]])
