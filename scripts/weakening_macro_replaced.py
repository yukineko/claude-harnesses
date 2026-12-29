"""Acknowledgement route for a DELETED macro-template test file (user ruling
2026-12-12, 「削除の承認経路を足す」).

check-test-weakening.py answers Undetermined (exit 2, not ackable) when a file
that existed at the base holds a `#[test]` inside a `macro_rules!` template and
the change is not a proven-safe shape. This module adds ONE ackable route, not a
safe shape (the 2026-12-08 ruling "no new safe shapes" stands): the macro file is
DELETED as a whole AND the same staged diff ADDS a new top-level
`<crate>/tests/*.rs` file defining a `#[test] fn` for every test name the old
file generated. The verdict is then the ordinary finding `macro-file-replaced`,
which blocks (exit 1) unless the commit message carries
`test-weakening-justified: <deleted path>:macro-file-replaced - <reason>`.

What the route proves: every enumerated NAME exists in the replacement. What it
does NOT prove: that the replacement's bodies and asserts were carried over (an
emptied body passes). The finding text says so; the ack reason is where a human
vouches for it.

Second route (user ruling 2026-12-21, backlog 4c9b5b32 item 1, 「gate に ack
経路を追加」): a deleted macro file whose generated names CANNOT be enumerated
passes only when the commit message carries
`test-weakening-justified: <deleted path>:macro-file-unenumerable - <reason>`.
Without that exact line it stays Undetermined (exit 2) as before. The line
vouches for the deletion of that one file only; nothing is proven about the
removed tests, which is exactly what the human reason states.

Stricter than ackable: a replacement missing any name, no replacement, names that
cannot be enumerated (without the second route's line), a replacement carrying `#[cfg..]`/`#[ignore..]` (the name
may not run), or a replacement name already claimed by another deleted file in
the same diff, all stay Undetermined (exit 2, not ackable).

Name enumeration is deliberately narrow; anything else returns None and the
caller keeps its Undetermined answer (not enumerable is never a pass):
  - every `macro_rules!` that defines any `fn` must be an enumerated template
    (a template whose test attribute is an argument, `#[$a] fn $n`, is a fn the
    invocation counter cannot see, so the whole file is not enumerable);
  - template = one arm `($(#[$m:meta])* $name:ident<sep> ...) => { ... }`, the
    optional attribute-repetition prefix being exactly that, `<sep>` `,` or `:`;
    every `#[test] fn` is `fn $name`; no other `$(`, no other attribute, no call
    of another file-local macro;
  - every invocation starts with optional non-`cfg` attributes, then a plain
    identifier followed by `,` or `:`;
  - plain `#[test] fn`s outside templates are collected as well.
"""

from __future__ import annotations

import re

_DEF_RE = re.compile(r"\bmacro_rules\s*!\s*([A-Za-z_]\w*)\s*\{")
_ANY_RE = re.compile(r"\bmacro_rules\s*!")
_TEST_ATTR_RE = re.compile(r"#\s*\[\s*(?:[A-Za-z_]\w*\s*::\s*)*test\s*\]")
_FN_AFTER_RE = re.compile(r"(?:\s*#\s*\[[^\]]*\])*\s*(?:async\s+)?fn\s+(\$?[A-Za-z_]\w*)")
_PREFIX = r"(?:\$\(\s*#\s*\[\s*\$(?P<m>[A-Za-z_]\w*)\s*:\s*meta\s*\]\s*\)\*\s*)?"
_FIRST_PARAM_RE = re.compile(r"\A\s*\(\s*" + _PREFIX + r"\$(?P<n>[A-Za-z_]\w*)\s*:\s*ident\s*(?:,|:)")
_ARM_RE = re.compile(r"\A\s*(\([^{}]*\))\s*=>\s*\{", re.S)
_MACRO_CALL_RE = re.compile(r"(?<![\w$])([A-Za-z_]\w*)\s*!\s*[(\[{]")
_FN_WORD_RE = re.compile(r"\bfn\b")
_ATTR_ANY_RE = re.compile(r"#\s*\[")
_INVOC_RE = re.compile(r"\s*((?:#\s*\[[^\]]*\]\s*)*)([A-Za-z_]\w*)\s*(?:,|:(?!:)|\Z)")
_CFG_IGNORE_RE = re.compile(r"#\s*!?\s*\[\s*(?:cfg|cfg_attr|ignore)\b")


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


_REP_MATCHER_RE = re.compile(
    r"\A\s*\(\s*\$\(\s*\$(?P<n>[A-Za-z_]\w*)\s*:\s*ident\s*"
    r"(?P<mid>(?:(?:=>|:|,|=)\s*\$[A-Za-z_]\w*\s*:\s*(?:expr|literal|ident)\s*)?)"
    r"(?P<t>[;,])\s*\)\*\s*\)\Z")
_REP_BODY_RE = re.compile(r"\A\s*\$\((.*)\)\*\s*\Z", re.S)


def _rep_template_terminator(rp, inner: str):
    """Validate the body of a `($($n:ident <sep> $v:frag ...<term>)*)` arm: exactly
    one `$( ... )*` wrapping only `#[test] fn $n` items. Returns the terminator
    or None."""
    bm = _REP_BODY_RE.match(inner)
    if bm is None:
        return None
    rest = bm.group(1)
    if "$(" in rest or ")*" in rest:
        return None
    tests = list(_TEST_ATTR_RE.finditer(rest))
    if not tests or len(_ATTR_ANY_RE.findall(rest)) != len(tests) or len(_FN_WORD_RE.findall(rest)) != len(tests):
        return None
    for t in tests:
        fm = _FN_AFTER_RE.match(rest, t.end())
        if fm is None or fm.group(1) != "$" + rp.group("n"):
            return None
    return rp.group("t")


def _rep_invocation_names(arg: str, spec):
    """Names in an invocation `m! { a => X; b => Y; }` of a repetition template,
    or None when any item is not certainly parseable."""
    _, term, mid = spec
    arg = arg.strip()
    if arg == "":
        return None  # zero items: nothing to enumerate, do not guess
    if not arg.endswith(term):
        return None
    items, depth, cur = [], 0, []
    for c in arg:
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return None
        if c == term and depth == 0:
            items.append("".join(cur))
            cur = []
        else:
            cur.append(c)
    if depth != 0 or "".join(cur).strip():
        return None
    sep = re.match(r"(=>|:|,|=)", mid).group(1) if mid else None
    names = []
    for it in items:
        if term == "," and re.search(r"[<>|]", it):
            return None  # commas inside generics/closures are ambiguous
        im = re.match(r"\s*([A-Za-z_]\w*)\s*", it)
        if im is None:
            return None
        tail = it[im.end():]
        if sep is None:
            if tail.strip():
                return None
        elif not tail.startswith(sep) or (sep == ":" and tail.startswith("::")):
            return None
        names.append(im.group(1))
    return names


def enumerate_test_names(masked: str):
    """Set of test fn names `masked` (comment/string-masked source) defines or
    generates, or None when they cannot be enumerated."""
    defs = []  # (name, start, body_start, body_end, end)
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

    local = {d[0] for d in defs}
    found = []
    templates = {}  # macro name -> has `$(#[$m:meta])*` prefix
    for name, _s, b0, b1, _e in defs:
        body = masked[b0:b1]
        if not _TEST_ATTR_RE.search(body):
            if _FN_WORD_RE.search(body):
                return None  # defines a fn, attribute not literal `test`: not seen
            continue
        arm = _ARM_RE.match(body)
        if arm is None:
            return None
        arm_open = arm.end() - 1
        arm_close = _close(body, arm_open)
        if arm_close is None or body[arm_close + 1:].strip() not in ("", ";"):
            return None  # more than one arm
        matcher, inner = arm.group(1), body[arm_open + 1:arm_close]
        rp = _REP_MATCHER_RE.match(matcher)
        if rp is not None:
            term = _rep_template_terminator(rp, inner)
            if term is None:
                return None
            templates[name] = ("rep", rp.group("t"), rp.group("mid").strip())
            continue
        fp = _FIRST_PARAM_RE.match(matcher)
        if fp is None:
            return None
        meta = fp.group("m")
        if matcher.count("$(") != (1 if meta else 0):
            return None
        rest = inner
        if meta:
            rep = re.compile(r"\$\(\s*#\s*\[\s*\$" + re.escape(meta) + r"\s*\]\s*\)\*")
            if len(rep.findall(inner)) != 1:
                return None
            rest = rep.sub("", inner)
        if "$(" in rest or any(c.group(1) in local for c in _MACRO_CALL_RE.finditer(rest)):
            return None
        tests = list(_TEST_ATTR_RE.finditer(rest))
        if len(_ATTR_ANY_RE.findall(rest)) != len(tests) or len(_FN_WORD_RE.findall(rest)) != len(tests):
            return None  # other attribute, or a fn that is not a `#[test] fn`
        for t in tests:
            fm = _FN_AFTER_RE.match(rest, t.end())
            if fm is None or fm.group(1) != "$" + fp.group("n"):
                return None
        templates[name] = bool(meta)

    for name, has_meta in templates.items():
        pat = re.compile(r"(?<![\w$])" + re.escape(name) + r"\s*!\s*([(\[{])")
        for m in pat.finditer(masked):
            d = in_def(m.start())
            if d is not None:
                if d[0] == name:
                    continue
                return None
            cl = _close(masked, m.end() - 1)
            if cl is None:
                return None
            if isinstance(has_meta, tuple):
                names = _rep_invocation_names(masked[m.end():cl], has_meta)
                if names is None or not _item_level(masked, m.start()):
                    return None
                found.extend(names)
                continue
            first = _INVOC_RE.match(masked[m.end():cl])
            if first is None:
                return None
            attrs = first.group(1)
            if attrs and (not has_meta or re.search(r"\bcfg", attrs)):
                return None
            if not _item_level(masked, m.start()):
                return None
            found.append(first.group(2))

    for t in _TEST_ATTR_RE.finditer(masked):
        if in_def(t.start()) is not None:
            continue
        fm = _FN_AFTER_RE.match(masked, t.end())
        if fm is None or fm.group(1).startswith("$") or not _item_level(masked, t.start()):
            return None
        found.append(fm.group(1))
    if len(set(found)) != len(found):
        return None  # a duplicated name (e.g. in two `mod`s) would be counted once
    return set(found)


def _item_level(masked: str, pos: int) -> bool:
    """True when `pos` is at item level: file top level or inside `mod x { }`
    blocks only. A fn body, `const _: () = { }`, parenthesis or bracket makes a
    `#[test]` there not collected by rustc."""
    stack = []
    for i in range(pos):
        c = masked[i]
        if c in "([":
            stack.append(False)
        elif c == "{":
            stack.append(bool(re.search(r"\bmod\s+[A-Za-z_]\w*\s*\Z", masked[max(0, i - 80):i])))
        elif c in ")]}":
            if not stack:
                return False
            stack.pop()
    return all(stack)


def has_test_template(masked: str) -> bool:
    """True when some `macro_rules!` body in `masked` contains a `#[test]`; an
    unclosable body counts as True (cannot determine -> the stricter route)."""
    for m in _DEF_RE.finditer(masked):
        cl = _close(masked, m.end() - 1)
        if cl is None or _TEST_ATTR_RE.search(masked[m.end():cl]):
            return True
    return False


def split_macro_renames(pairs: list, read_old) -> list:
    """A rename `(old, new)` whose SOURCE is a macro-template test file is judged
    as delete(old) + add(new): git pairs a similar replacement with the deleted
    file as a rename, which the ordinary scan can only call Undetermined (any
    rename of such a file already is). Split, the route's every condition then
    applies to `new` (top-level tests/*.rs, all names, item level, no cfg/ignore);
    a rename that fails them stays Undetermined. Only a file whose `macro_rules!`
    TEMPLATE BODY holds a `#[test]` is split (a helper macro beside plain tests,
    or a `#[cfg(test)] mod`, is an ordinary rename). `read_old(path)` is the
    comment/string-masked base source or None."""
    out = []
    for old, new in pairs:
        src = read_old(old) if old and new and old != new and old.endswith(".rs") else None
        if src and has_test_template(src):
            out += [(old, None), (None, new)]
        else:
            out.append((old, new))
    return out


def crate_tests_dir(path: str):
    """`crates/<c>/tests/` prefix of `path`, or None."""
    parts = path.split("/")
    for i, p in enumerate(parts):
        if p == "tests" and i >= 1:
            return "/".join(parts[: i + 1]) + "/"
    return None


def old_names_enumerable(old_masked: str) -> bool:
    """True when the deleted file's generated test names can be listed."""
    return enumerate_test_names(old_masked) is not None


def replacement_detail(old_path: str, old_masked: str, added: list, undetermined, claimed=frozenset()):
    """`(detail, old_names)` for the `macro-file-replaced` finding, or raise
    `undetermined(msg)`. `added` is [(path, masked_source)] of files the same
    staged diff adds; `claimed` the names an earlier deleted file already used."""
    old_names = enumerate_test_names(old_masked)
    if old_names is None:
        raise undetermined(
            f"{old_path}: deleted macro-template test file whose generated test names "
            "cannot be enumerated; removed generated tests cannot be ruled out")
    tdir = crate_tests_dir(old_path)
    repl = [(p, s) for p, s in added
            if tdir and p.startswith(tdir) and p.endswith(".rs") and "/" not in p[len(tdir):]]
    if not repl:
        raise undetermined(
            f"{old_path}: #[test] inside a macro_rules! template in a file deleted at the "
            "base, and the same diff adds no replacement test file directly under "
            f"{tdir or 'the same crate tests/ dir'}*.rs; removed generated tests cannot be ruled out")
    have = set()
    for p, s in repl:
        n = None if _CFG_IGNORE_RE.search(s) else enumerate_test_names(s)
        if n is None:
            raise undetermined(
                f"{old_path}: replacement file {p} test names cannot be enumerated "
                "(or it carries #[cfg..]/#[ignore..], so a name may not run)")
        have |= n
    missing = sorted(old_names - have)
    if missing:
        raise undetermined(
            f"{old_path}: replacement under {tdir} lacks generated test name(s) "
            f"{', '.join(missing)}; not ackable until every name is defined")
    shared = sorted(old_names & set(claimed))
    if shared:
        raise undetermined(
            f"{old_path}: replacement name(s) {', '.join(shared)} are also needed by another "
            "deleted macro file in this diff; one replacement fn cannot cover two deleted tests")
    return (f"macro-template test file deleted; {len(old_names)} enumerated test name(s) "
            f"present in {', '.join(sorted(p for p, _ in repl))}. Names only: CHECK that the "
            "replacement bodies and asserts carry the old ones over, and name that file in the "
            "ack reason"), old_names


def add_finding(results: list, old: str, old_masked: str, added: list, acked: set, undetermined) -> None:
    """Append the ackable `macro-file-replaced` finding for the deleted `old`
    (or raise `undetermined`). The deleted file's own invocation-count drops
    (`test-removed`, "invocations of test-generating macro ...") are subsumed
    by the enumerated-name check."""
    # Second route: an acknowledged deletion of a non-enumerable macro file.
    unenum = "macro-file-unenumerable"
    if (old, unenum) in acked and enumerate_test_names(old_masked) is None:
        results[:] = [r for r in results if not (
            r["path"] == old and r["kind"] == "test-removed"
            and r["detail"].startswith("invocations of test-generating macro"))]
        results.append({"path": old, "kind": unenum,
                        "detail": "deleted macro-template test file whose generated test names "
                                  "cannot be enumerated (human-acknowledged deletion)",
                        "acknowledged": True, "covered": []})
        return
    kind = "macro-file-replaced"
    # User ruling 2026-12-29 (「ゲートに裁定での削除を許す」): a whole-file deletion of a
    # macro-template test file whose generated names ARE enumerable may be acknowledged by a
    # `test-weakening-justified: <path>:test-removed` line even when no
    # replacement redefines every name. Only the `:test-removed` kind counts: a `:macro-file-replaced`
    # ack still means "every name is redefined" (tests 16c-16e of the 20261212 suite).
    # Without that line the replacement check below still runs.
    if old_names_enumerable(old_masked) and (old, "test-removed") in acked:
        results[:] = [r for r in results if not (
            r["path"] == old and r["kind"] == "test-removed"
            and r["detail"].startswith("invocations of test-generating macro"))]
        results.append({"path": old, "kind": kind,
                        "detail": "deleted macro-template test file; its generated tests are removed "
                                  "(human-acknowledged deletion)",
                        "acknowledged": True, "covered": []})
        return
    claimed = set()
    for r in results:
        if r["kind"] == kind:
            claimed |= set(r.get("covered", ()))
    detail, names = replacement_detail(old, old_masked, added, undetermined, claimed)
    results[:] = [r for r in results if not (
        r["path"] == old and r["kind"] == "test-removed"
        and r["detail"].startswith("invocations of test-generating macro"))]
    results.append({"path": old, "kind": kind, "detail": detail,
                    "acknowledged": (old, kind) in acked, "covered": sorted(names)})
