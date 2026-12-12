"""Acknowledgement route for a DELETED macro-template test file (user ruling
2026-12-12, 「削除の承認経路を足す」).

check-test-weakening.py answers Undetermined (exit 2, not ackable) when a file
that existed at the base holds a `#[test]` inside a `macro_rules!` template and
the change is not a proven-safe shape. This module adds ONE ackable route, not a
safe shape (the 2026-12-08 ruling "no new safe shapes" stands): the macro file is
DELETED as a whole AND the same staged diff ADDS a new file under the same
crate's `tests/` dir that defines a `#[test] fn` for every test name the old
file generated. The verdict is then the ordinary finding
`macro-file-replaced`, which blocks (exit 1) unless the commit message carries
`test-weakening-justified: <deleted path>:macro-file-replaced - <reason>`.

Stricter choice for a missing name: a replacement that lacks any generated name
is NOT ackable -- `Undetermined` listing the missing names (exit 2). An
`assertion-removed` per name would let a justification line launder a removed
test; here the names must be present before an ack can even be considered.

Name enumeration is deliberately narrow. Names are computed only when every
`macro_rules!` template that holds a `#[test]` is one `{ ($name:ident, ...) =>
{ ... } }` arm whose every `#[test] fn` is `fn $name` (the FIRST matcher
parameter), no repetition `$(`, the template calls no other file-local macro, and every
invocation of it outside the definitions starts with a plain identifier. Plain
`#[test] fn`s outside templates are collected as well. Anything else (literal
fn name inside a template, `$(`, a non-ident first argument, an invocation
inside another macro body, a `#[test]` not followed by a `fn`) returns None, and
the caller keeps its Undetermined answer: not enumerable is never a pass.
"""

from __future__ import annotations

import re

_DEF_RE = re.compile(r"\bmacro_rules\s*!\s*([A-Za-z_]\w*)\s*\{")
_ANY_RE = re.compile(r"\bmacro_rules\s*!")
_TEST_ATTR_RE = re.compile(r"#\s*\[\s*(?:[A-Za-z_]\w*\s*::\s*)*test\s*\]")
_FN_AFTER_RE = re.compile(r"(?:\s*#\s*\[[^\]]*\])*\s*(?:async\s+)?fn\s+(\$?[A-Za-z_]\w*)")
_FIRST_PARAM_RE = re.compile(r"\A\s*\(\s*\$([A-Za-z_]\w*)\s*:\s*ident\b")
_ARM_RE = re.compile(r"\A\s*(\([^{}]*\))\s*=>\s*\{", re.S)
_MACRO_CALL_RE = re.compile(r"(?<![\w$])([A-Za-z_]\w*)\s*!\s*[(\[{]")


def _close(masked: str, open_idx: int):
    pairs = {"(": ")", "[": "]", "{": "}"}
    stack = []
    for i in range(open_idx, len(masked)):
        c = masked[i]
        if c in pairs:
            stack.append(pairs[c])
        elif c in ")]}":
            if not stack or stack.pop() != c:
                return None
            if not stack:
                return i
    return None


def enumerate_test_names(masked: str):
    """Set of test fn names `masked` (comment/string-masked source) defines or
    generates, or None when they cannot be enumerated."""
    defs = []  # (name, start, body_start, body_end_exclusive_of_close, end)
    for m in _DEF_RE.finditer(masked):
        op = m.end() - 1
        cl = _close(masked, op)
        if cl is None:
            return None
        defs.append((m.group(1), m.start(), op + 1, cl, cl + 1))
    if len(defs) != len(_ANY_RE.findall(masked)):
        return None  # a `macro_rules!` form not understood

    def in_def(pos):
        return next((d for d in defs if d[1] <= pos < d[4]), None)

    names = set()
    template_macros = {}  # macro name -> bool (generates tests)
    for name, _s, b0, b1, _e in defs:
        body = masked[b0:b1]
        if not _TEST_ATTR_RE.search(body):
            continue
        arm = _ARM_RE.match(body)
        if arm is None:
            return None
        arm_open = arm.end() - 1
        arm_close = _close(body, arm_open)
        if arm_close is None or body[arm_close + 1:].strip() not in ("", ";"):
            return None  # more than one arm
        matcher, inner = arm.group(1), body[arm_open + 1:arm_close]
        if "$(" in matcher or "$(" in inner:
            return None
        fp = _FIRST_PARAM_RE.match(matcher)
        if fp is None:
            return None
        local = {d[0] for d in defs}
        if any(c.group(1) in local for c in _MACRO_CALL_RE.finditer(inner)):
            return None  # template invoking a file-local macro: not followed
        for t in _TEST_ATTR_RE.finditer(inner):
            fm = _FN_AFTER_RE.match(inner, t.end())
            if fm is None or fm.group(1) != "$" + fp.group(1):
                return None
        template_macros[name] = True

    for name in template_macros:
        pat = re.compile(r"(?<![\w$])" + re.escape(name) + r"\s*!\s*([(\[{])")
        for m in pat.finditer(masked):
            if in_def(m.start()) is not None:
                if in_def(m.start())[0] == name:
                    continue
                return None
            cl = _close(masked, m.end() - 1)
            if cl is None:
                return None
            first = re.match(r"\s*([A-Za-z_]\w*)\s*(?:,|\Z)", masked[m.end():cl])
            if first is None:
                return None
            names.add(first.group(1))

    for t in _TEST_ATTR_RE.finditer(masked):
        if in_def(t.start()) is not None:
            continue
        fm = _FN_AFTER_RE.match(masked, t.end())
        if fm is None or fm.group(1).startswith("$"):
            return None
        names.add(fm.group(1))
    return names


def crate_tests_dir(path: str):
    """`crates/<c>/tests/` prefix of `path`, or None."""
    parts = path.split("/")
    for i, p in enumerate(parts):
        if p == "tests" and i >= 1:
            return "/".join(parts[: i + 1]) + "/"
    return None


def replacement_detail(old_path: str, old_masked: str, added: list, undetermined):
    """Detail string for the `macro-file-replaced` finding, or raise
    `undetermined(msg)`. `added` is [(path, masked_source)] of files the same
    staged diff adds."""
    old_names = enumerate_test_names(old_masked)
    if old_names is None:
        raise undetermined(
            f"{old_path}: deleted macro-template test file whose generated test names "
            "cannot be enumerated; removed generated tests cannot be ruled out")
    tdir = crate_tests_dir(old_path)
    repl = [(p, s) for p, s in added if tdir and p.startswith(tdir) and p.endswith(".rs")]
    if not repl:
        raise undetermined(
            f"{old_path}: #[test] inside a macro_rules! template in a file deleted at the "
            "base, and the same diff adds no replacement test file under "
            f"{tdir or 'the same crate tests/ dir'}; removed generated tests cannot be ruled out")
    have = set()
    for p, s in repl:
        n = enumerate_test_names(s)
        if n is None:
            raise undetermined(
                f"{old_path}: replacement file {p} test names cannot be enumerated")
        have |= n
    missing = sorted(old_names - have)
    if missing:
        raise undetermined(
            f"{old_path}: replacement under {tdir} lacks generated test name(s) "
            f"{', '.join(missing)}; not ackable until every name is defined")
    return (f"macro-template test file deleted; all {len(old_names)} generated test name(s) "
            f"defined in {', '.join(sorted(p for p, _ in repl))}")


def add_finding(results: list, old: str, old_masked: str, added: list, acked: set, undetermined) -> None:
    """Append the ackable `macro-file-replaced` finding for the deleted `old`
    (or raise `undetermined`). The deleted file's own invocation-count drops
    (`test-removed`, "invocations of test-generating macro ...") are subsumed:
    every generated name was verified present in the replacement."""
    kind = "macro-file-replaced"
    detail = replacement_detail(old, old_masked, added, undetermined)
    results[:] = [r for r in results if not (
        r["path"] == old and r["kind"] == "test-removed"
        and r["detail"].startswith("invocations of test-generating macro"))]
    results.append({"path": old, "kind": kind, "detail": detail,
                    "acknowledged": (old, kind) in acked})
