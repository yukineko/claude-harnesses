"""An invocation re-pointed to ANOTHER in-file `macro_rules!` template.

`macro_swap_detail` returns a finding detail (kind `assertion-changed`,
acknowledgeable) only for this proven shape, and None otherwise (the caller
then keeps its fail-closed Undetermined). ALL must hold:

1. the ordered raw texts of every `macro_rules!` definition are identical on
   both sides and non-empty (no template added, removed or edited);
2. every template that is swapped from or to holds only `#[test]` attributes
   (no `#[ignore]`, `#[should_panic]`, `#[cfg..]`, inner attributes), no `$(`
   repetition (whitespace between `$` and `(` included), exactly one arm
   (one `=>`), no nested invocation of anything but a std macro (a fixed
   list), and the same non-zero number of `#[test]`;
3. the invocations of the file-local macros are the same in number and order;
   an invocation pair that differs differs ONLY in the macro name and the first
   argument (the test name, a bare identifier on both sides); the macro of the
   new side is defined in the same file; argument count is the same and every
   other argument is raw-identical;
4. at least one pair differs, and everything outside the invocations is
   identical, raw and masked, once whole-line comments (`//`, `///`, `//!`,
   `/* */` lines, found with the gate mask by
   `weakening_reanchor_args._comment_line_idx`) are dropped from both sides.
   Trailing comments after code are compared. A NUL / \x01 / \x02 in either
   source gives None.

Reported by check-test-weakening as `assertion-changed`; the per-macro
`test-removed` count of weakening_macro_resolve skips a file for which this
shape holds (same total, same #[test] count per invocation, nothing else).

What it does NOT show: that the new template asserts the same thing. The
moved tests may check something else, which is why the finding is ackable and
never clean.
"""

from __future__ import annotations

import re

import weakening_macro_fnbody as _fb
import weakening_reanchor_args as _ra

_ATTR_ANY_RE = re.compile(r"#\s*!?\s*\[")
_ATTR_TEST_RE = re.compile(r"#\s*\[\s*test\s*\]")
_REPEAT_RE = re.compile(r"\$\s*\(")  # `$(` with any whitespace between
_NESTED_MACRO_RE = re.compile(r"(?<![A-Za-z0-9_])([A-Za-z_][A-Za-z0-9_]*)\s*!(?!=)")
_STD_MACROS = frozenset({
    "stringify", "concat", "format", "assert", "assert_eq", "assert_ne",
    "debug_assert", "debug_assert_eq", "debug_assert_ne", "matches", "panic",
    "vec", "println", "eprintln", "print", "eprint", "write", "writeln",
    "unreachable", "todo", "unimplemented", "line", "column", "file",
    "module_path", "env", "include_str"})
_IDENT_RE =re.compile(r"\A\s*[A-Za-z_][A-Za-z0-9_]*\s*\Z")


def _split_top(masked: str, a: int, b: int):
    """Top-level comma split offsets of `masked[a:b]`: list of (s, e), or None."""
    parts, depth, s = [], 0, a
    for k in range(a, b):
        c = masked[k]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return None
        elif c == "," and depth == 0:
            parts.append((s, k))
            s = k + 1
    if depth != 0:
        return None
    parts.append((s, b))
    return parts


def _calls(raw: str, masked: str, names: set):
    """Ordered `(start, end, name, [(raw_arg, masked_arg)])` of every
    file-local macro invocation, or None when one cannot be read."""
    found = []
    for name in sorted(names):
        rx = re.compile(r"(?<![A-Za-z0-9_])(" + re.escape(name) + r")\s*!(?!=)\s*([({\[])?")
        for m in rx.finditer(masked):
            if m.group(2) is None:
                return None
            close = _fb._close(masked, m.end() - 1)
            if close is None:
                return None
            spans = _split_top(masked, m.end(), close)
            if spans is None:
                return None
            found.append((m.start(), close + 1, name,
                          [(raw[s:e], masked[s:e]) for s, e in spans]))
    return sorted(found, key=lambda t: t[0])


def _def_texts(masked: str):
    """`{name: masked definition text}`, or None."""
    out = {}
    for m in _fb._MACRO_DEF_RE.finditer(masked):
        close = _fb._close(masked, m.end() - 1)
        if close is None:
            return None
        out[m.group(1)] = masked[m.start():close + 1]
    return out


def _tests_of(defn: str):
    """Number of `#[test]` of a template definition, or None when it holds any
    other attribute, a repetition, more than one arm, or a nested invocation of
    anything but a std macro (not provably one test per invocation: per-arm
    counting is deliberately NOT done, an unclear template is refused)."""
    if _REPEAT_RE.search(defn) or defn.count("=>") != 1:
        return None
    for m in _NESTED_MACRO_RE.finditer(defn):
        if m.group(1) not in _STD_MACROS and m.group(1) != "macro_rules":
            return None
    if len(_ATTR_ANY_RE.findall(defn)) != len(_ATTR_TEST_RE.findall(defn)):
        return None
    return len(_ATTR_TEST_RE.findall(defn))


def _outside(text: str, calls: list, idxs: set) -> str:
    """`text` without the invocations (each replaced by a separator) and
    without the whole-line comment lines `idxs` (any number, any length)."""
    text = _ra._fill_lines(text, idxs, "\x02")
    parts, prev = [], 0
    for s, e, _n, _a in calls:
        parts.append(text[prev:s])
        prev = e
    parts.append(text[prev:])
    return _ra._drop_filled_lines("\x01".join(parts), "\x02")


def swap_plan(raw_b: str, raw_a: str, mask, check_outside: bool = True):
    """`(cb, ca, swapped)` -- the file-local invocations of each side and the
    number of validated swapped pairs -- or None when conditions 1-3 (and, with
    `check_outside`, 4) of the module docstring do not all hold.
    `mask(text)` is the gate's `_mask_noncode` bound to the path."""
    if any(c in raw_b or c in raw_a for c in ("\0", "\x01", "\x02")):
        return None  # these mark dropped lines / cut invocations below
    masked_b, masked_a = mask(raw_b), mask(raw_a)
    if len(masked_b) != len(raw_b) or len(masked_a) != len(raw_a):
        return None
    db = _fb._macro_defs(raw_b, masked_b)
    da = _fb._macro_defs(raw_a, masked_a)
    if db is None or da is None or db[0] != da[0] or not db[0]:
        return None
    names = db[1]
    defs = _def_texts(masked_a)
    if defs is None or set(defs) != names:
        return None
    cb = _calls(raw_b, masked_b, names)
    ca = _calls(raw_a, masked_a, names)
    if cb is None or ca is None or len(cb) != len(ca):
        return None
    if check_outside:
        ib_, ia_ = _ra._comment_line_idx(raw_b, mask), _ra._comment_line_idx(raw_a, mask)
        if (_outside(raw_b, cb, ib_) != _outside(raw_a, ca, ia_)
                or _outside(masked_b, cb, ib_) != _outside(masked_a, ca, ia_)):
            return None
    swapped = 0
    for (sb, eb, nb, argb), (sa, ea, na, arga) in zip(cb, ca):
        if raw_b[sb:eb] == raw_a[sa:ea]:
            continue
        if nb == na or na not in defs or nb not in defs:
            return None
        tb, ta = _tests_of(defs[nb]), _tests_of(defs[na])
        if tb is None or ta is None or tb != ta or tb < 1:
            return None
        if len(argb) != len(arga) or not argb:
            return None
        if not (_IDENT_RE.match(argb[0][1]) and _IDENT_RE.match(arga[0][1])):
            return None
        if any(rb[0] != ra[0] for rb, ra in zip(argb[1:], arga[1:])):
            return None
        swapped += 1
    if not swapped:
        return None
    return cb, ca, swapped


def macro_swap_detail(raw_b: str, raw_a: str, mask):
    plan = swap_plan(raw_b, raw_a, mask)
    if plan is None:
        return None
    swapped = plan[2]
    return (f"{swapped} invocation(s) re-pointed to another in-file macro_rules! "
            "template (name argument may change; templates, argument shape, "
            "generated #[test] count, invocation total and all other code identical)")
