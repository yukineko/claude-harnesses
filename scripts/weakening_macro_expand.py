"""Two proven-safe shapes for an integration test file holding `macro_rules!`
test templates (user ruling 2026-12-06; RED repro
scripts/test_check_test_weakening_macro_expand_safe_shapes_20261206.py).

Used by `scripts/check-test-weakening.py` (`scan`), which otherwise refuses any
change to such a file (exit 2) because removed generated tests cannot be ruled
out. `expand_or_untouched_is_safe` returns True only when ALL of these hold:

  per macro defined in the BASE file, one of
    untouched  the template is byte-identical at HEAD and its invocations are
               byte-identical (raw text); the ORDERED list of all kept
               templates and invocations, by position, must be equal base to
               head (a reorder, addition or drop is not proven).
    expanded   the template is gone at HEAD, no invocation of it remains, the
               template is a single restricted rule (word-token arguments, no
               repetition), no identifier argument also occurs as an
               identifier in the template body (macro hygiene), and every base
               invocation, textually expanded, equals (token-normalised) a
               distinct plain `#[test]` fn that HEAD gained.
  and, for the whole file,
    - HEAD has no template that is new or changed;
    - no plain `#[test]` fn of the base is removed or changed (name and
      normalised body, as a multiset); no plain test at HEAD mentions `cfg`;
    - every template, invocation and plain `#[test]` fn (both sides) starts at
      brace/paren/bracket depth 0 and does not directly follow an attribute;
    - with all of those removed (no marker left), the remaining RAW text --
      comments and string/char literals included -- is identical base to head
      (blank lines ignored), except (a) single-line `const` / `static` items
      whose name occurs exactly once as an identifier in the RAW text outside
      comments (string literals count: an inline `{NAME}` capture hides
      there), and (b) top-level `const` / `static` items of ANY length proven
      unreferenced: every raw-text occurrence of the name outside the item
      and outside comments sits in a plain `#[test]` fn (whose own name is
      itself unreferenced) or in another proven-unreferenced top-level item
      (`_unreached_changed_consts`; any `use`, type/impl item, macro text or
      string occurrence outside such spans blocks). A file that fails
      `_opaque` refuses every cut: out-of-file `mod x;`, `#[macro_use]`, `r#`,
      `$ident!`, `$crate`, non-ASCII code, `extern crate`, std/core/alloc/
      serde_json `mod`, restricted `use` leaves (FO-11/FO-12: a foreign leaf
      naming std/core/alloc/serde_json is opaque), unlisted macro calls and
      unlisted attributes -- see `_opaque` for exactly what is and is not
      checked. This
      proves "no GENERATED test reads it", not "no test reads it". Case (a)
      also refuses an inline `{NAME` occurrence in the raw text. Any change to `use`, `fn`, `impl`, `mod`, attributes, a
      literal or a comment outside those items is not proven;
    - (check-test-weakening.py also calls `changed_fn_hits_template` before the
      3rd/4th shapes: a changed fn named in a template body is not proven.)
      KNOWN GAPS (backlog): a helper passed as a macro argument (`$check`) and
      transitive reach (template -> fn -> changed fn) are not seen;
    - no assertion-style call is lost.

Everything else returns False, and the caller keeps its Undetermined answer.
Not being able to prove the shape is never a pass. The ordinary count findings
still run afterwards on the same file.
"""

from __future__ import annotations

import difflib
import re
from collections import Counter

import weakening_callassert

_MACRO_DEF_RE = re.compile(r"\bmacro_rules\s*!\s*([A-Za-z_][A-Za-z0-9_]*)\s*\{")
_MACRO_ANY_RE = re.compile(r"\bmacro_rules\s*!")
_PARAM_RE = re.compile(r"\$([A-Za-z_][A-Za-z0-9_]*)\s*:\s*([A-Za-z_][A-Za-z0-9_]*)")
_FRAGS = {"ident", "expr", "ty", "literal", "tt"}
_WORD_RE = re.compile(r"[A-Za-z0-9_]+\Z")
_TEST_ATTR_RE = re.compile(r"#\s*\[\s*(?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*test\s*\]")
_FN_RE = re.compile(r"\bfn\s+\$?[A-Za-z_][A-Za-z0-9_]*")
# A `//` comment is ONE token that keeps its terminating newline: the newline
# is what ends the comment, so dropping it (as plain whitespace) let a comment
# swallow the code after it and still normalise equal (backlog 17215080).
_TOKEN_RE = re.compile(r'"(?:\\.|[^"\\])*"|//[^\n]*(?:\n|\Z)|\w+|[^\w\s]', re.S)
_OPEN = "([{"
_CLOSE = ")]}"


def _close(masked: str, open_idx: int):
    """Index of the bracket closing the one at `open_idx` (masked text: no
    literals or comments), or None."""
    depth = 0
    for i in range(open_idx, len(masked)):
        c = masked[i]
        if c in _OPEN:
            depth += 1
        elif c in _CLOSE:
            depth -= 1
            if depth == 0:
                return i
            if depth < 0:
                return None
    return None


def _norm(raw: str) -> tuple:
    return tuple(_TOKEN_RE.findall(raw))


def _templates(masked: str):
    """{name: (start, end_exclusive)} or None (duplicate, unbalanced, or a
    `macro_rules!` not of the `name {` form)."""
    found = _MACRO_DEF_RE.findall(masked)
    if len(_MACRO_ANY_RE.findall(masked)) != len(found):
        return None
    out: dict = {}
    for m in _MACRO_DEF_RE.finditer(masked):
        end = _close(masked, m.end() - 1)
        if end is None or m.group(1) in out:
            return None
        out[m.group(1)] = (m.start(), end + 1)
    return out


def template_test_count(code: str, test_attr_re) -> int:
    """`#[test]` attributes located inside a `macro_rules!` template of the
    (comment/literal-masked) `code`, whatever the fn is named (e6909068). When
    the macro definitions cannot be delimited (`_templates` is None) the
    cannot-determine answer is the restrictive one: every `#[test]` counts."""
    if not _MACRO_ANY_RE.search(code):
        return 0
    spans = _templates(code)
    attrs = [m.start() for m in test_attr_re.finditer(code)]
    if spans is None:
        return len(attrs)
    return sum(1 for p in attrs if any(a <= p < b for a, b in spans.values()))


def _inside(pos: int, spans) -> bool:
    return any(a <= pos < b for a, b in spans)


def _invocations(masked: str, name: str, tpl_spans, inside_ok: bool = False):
    """[(start, end_exclusive, open_idx, close_idx)] of `name!(..)` outside every
    template span, or None when one cannot be delimited or lies inside a
    template. With `inside_ok` (the macro's own template is kept byte-identical)
    a call inside ANOTHER template is skipped: that text is itself compared
    byte-for-byte as a kept template (j5: a template calling a same-file
    helper macro)."""
    out = []
    pat = re.compile(r"(?<![\w$])" + re.escape(name) + r"\s*!\s*([(\[{])")
    for m in pat.finditer(masked):
        if _inside(m.start(), tpl_spans):
            if inside_ok:
                continue
            return None
        op = m.end() - 1
        cl = _close(masked, op)
        if cl is None:
            return None
        end = cl + 1
        semi = re.compile(r"\s*;").match(masked, end)
        if semi:
            end = semi.end()
        out.append((m.start(), end, op, cl))
    return out


def _test_items(masked: str, tpl_spans):
    """[(start, end_exclusive)] of `#[test] fn .. { .. }` outside templates, or
    None if one cannot be delimited."""
    out = []
    for m in _TEST_ATTR_RE.finditer(masked):
        if _inside(m.start(), tpl_spans):
            continue
        fm = _FN_RE.search(masked, m.end())
        if fm is None:
            return None
        br = masked.find("{", fm.end())
        if br == -1:
            return None
        end = _close(masked, br)
        if end is None:
            return None
        out.append((m.start(), end + 1))
    return out


def _rule(raw: str, masked: str, span):
    """(params, transcriber raw, transcriber masked) for a template that is
    exactly one `($a:frag, ..) => { .. };` rule, else None."""
    a, b = span
    body_a = masked.index("{", a) + 1
    body_b = b - 1
    i = body_a
    while i < body_b and masked[i].isspace():
        i += 1
    if i >= body_b or masked[i] != "(":
        return None
    mc = _close(masked, i)
    if mc is None:
        return None
    matcher = raw[i + 1:mc]
    j = mc + 1
    while j < body_b and masked[j].isspace():
        j += 1
    if masked[j:j + 2] != "=>":
        return None
    j += 2
    while j < body_b and masked[j].isspace():
        j += 1
    if j >= body_b or masked[j] != "{":
        return None
    tc = _close(masked, j)
    if tc is None:
        return None
    rest = masked[tc + 1:body_b].strip()
    if rest not in ("", ";"):
        return None
    params = []
    for piece in matcher.split(","):
        pm = _PARAM_RE.fullmatch(piece.strip())
        if pm is None or pm.group(2) not in _FRAGS:
            return None
        params.append(pm.group(1))
    if len(set(params)) != len(params):
        return None
    t_raw, t_mask = raw[j + 1:tc], masked[j + 1:tc]
    if re.search(r"\$(?![A-Za-z_])", t_mask):
        return None
    if any(n not in params for n in re.findall(r"\$([A-Za-z_][A-Za-z0-9_]*)", t_mask)):
        return None
    return params, t_raw, t_mask


def _args(raw: str, masked: str, op: int, cl: int):
    """Top-level comma-separated args of an invocation, each required to be one
    word token; None otherwise."""
    parts, depth, last = [], 0, op + 1
    for i in range(op + 1, cl):
        c = masked[i]
        if c in _OPEN:
            depth += 1
        elif c in _CLOSE:
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(raw[last:i])
            last = i + 1
    parts.append(raw[last:cl])
    parts = [p.strip() for p in parts]
    if not all(_WORD_RE.match(p) for p in parts):
        return None
    return parts


def _expand(rule, args):
    params, t_raw, t_mask = rule
    if len(args) != len(params):
        return None
    sub = dict(zip(params, args))
    out, last = [], 0
    for m in re.finditer(r"\$([A-Za-z_][A-Za-z0-9_]*)", t_mask):
        out.append(t_raw[last:m.start()])
        out.append(sub[m.group(1)])
        last = m.end()
    out.append(t_raw[last:])
    return "".join(out)


_CONST_LINE_RE = re.compile(
    r"\s*(?:pub(?:\s*\([^()]*\))?\s+)?(?:const|static)\s+([A-Za-z_][A-Za-z0-9_]*)\s*:[^;{}]*;\s*\Z")


def _ends_with_outer_attr(prefix: str) -> bool:
    """True when `prefix` ends in a `]` that closes an OUTER attribute `#[..]`
    (which would attach to the next item) -- or when that cannot be told. An
    inner attribute `#![..]` attaches to the enclosing scope, not to the next
    item, so it answers False (m4: `#![allow(..)]` before a const)."""
    p = prefix.rstrip()
    if not p.endswith("]"):
        return False
    depth = 0
    for i in range(len(p) - 1, -1, -1):
        c = p[i]
        if c in _CLOSE:
            depth += 1
        elif c in _OPEN:
            depth -= 1
            if depth == 0:
                if c != "[":
                    return True
                before = p[:i].rstrip()
                if before.endswith("#!"):
                    return False
                return True
    return True


def _rest(raw: str, masked: str, spans):
    """`raw` (comments and string/char literals included) with every span removed
    (empty string, not a marker), as non-blank right-stripped lines -- or None
    when a span does not start at brace/paren/bracket depth 0 (judged on
    `masked`), directly follows an OUTER attribute `#[..]` (an inner attribute
    `#![..]` is exempt: it attaches to the enclosing scope, see
    `_ends_with_outer_attr`), or overlaps another span.
    The text is compared RAW so a change that only touches a literal or a
    comment is a change. Spans are removed without a marker, so this does NOT
    show where a span sat among the remaining items: positions are constrained
    only by the depth-0 / not-after-an-attribute rules, and the relative order
    of kept templates and invocations is checked separately (`kept_b/kept_a`)."""
    depth, depths = 0, []
    for c in masked:
        depths.append(depth)
        if c in _OPEN:
            depth += 1
        elif c in _CLOSE:
            depth -= 1
    out, last = [], 0
    for a, b in sorted(spans):
        if a < last or depths[a] != 0 or _ends_with_outer_attr(masked[:a]):
            return None
        out.append(raw[last:a])
        last = b
    out.append(raw[last:])
    return [ln.rstrip() for ln in "".join(out).split("\n") if ln.strip()]


def _hygiene_clash(rule, args) -> bool:
    """True when an identifier argument also occurs in the template body as an
    identifier that is not a `$param` reference: macro hygiene makes the
    textual expansion mean something else (a template-local `let x`)."""
    _, _, t_mask = rule
    words = set(re.findall(r"(?<![\w$])[A-Za-z_][A-Za-z0-9_]*", t_mask))
    return any(a in words for a in args if re.match(r"[A-Za-z_]", a))


def expand_or_untouched_from_source(before: str, after: str, path: str, mask) -> bool:
    """`expand_or_untouched_is_safe` with each side's masked text and comment
    spans taken from `mask(src, path, comments)` -- the caller's single lexer
    (`check-test-weakening._mask_noncode`)."""
    sb: list = []
    sa: list = []
    mb = mask(before, path, sb)
    ma = mask(after, path, sa)
    cb, amb_b = _classify_spans(before, sb)
    ca, amb_a = _classify_spans(after, sa)
    return expand_or_untouched_is_safe(before, after, mb, ma, cb, ca, amb_b or amb_a)


def plain_body_edit_from_source(before: str, after: str, path: str, mask):
    """Returns `list[str] | False`: the (non-empty) names of changed plain
    `#[test]` fns, or False. On the HAND-OFF route (no proven-safe shape
    matched) a list skips the Undetermined and the hand-off is NEVER clean: the
    caller appends one ackable `assertion-changed` finding per name (a
    count-preserving body edit is not provably non-weakening), and False there
    keeps Undetermined. On the earlier proven-safe-shape route the caller also
    appends those findings, so a list only ADDS findings there, and False means
    just "no extra finding" (the shape's own verdict stands). "Changed" ignores
    comments and whitespace outside string/char literals only. A list is
    returned only when the differences between base and
    head lie inside plain top-level `#[test]` fns that the templates and
    invocations never reach, and every attribute (`#[..]`, compared by raw text
    with whitespace removed) inside each test span is identical on both sides.
    Requires: no ambiguous lex and `_opaque` false on both sides; the
    `macro_rules!` templates byte-identical and the same set; every text outside
    the plain `#[test]` fns (invocations, helpers, consts, `use`s) byte-identical,
    EXCEPT that, only when that tests-only comparison fails (main's result is
    computed first and returned unchanged when it succeeds), top-level
    consts/statics proven unreferenced by `_unreached_changed_consts` (name
    unreachable from templates and invocations) are cut too; then every plain
    test that reads such an edited const through fn spans (under the `_opaque`
    attribute allowlist) is ALSO returned, so an unchanged test whose input
    changed still gets an ackable finding. A failing cut comparison returns
    False exactly as main did, so this only ever ADDS findings vs main;
    the same plain test names in the same order; every plain test whose text
    changed is proven unreferenced by `_unreferenced_items` on both sides (its
    name occurs only inside itself or other proven-unreferenced items). Anything
    undeterminable answers False, which keeps the caller's Undetermined."""
    sb: list = []
    sa: list = []
    mb = mask(before, path, sb)
    ma = mask(after, path, sa)
    cb, amb_b = _classify_spans(before, sb)
    ca, amb_a = _classify_spans(after, sa)
    if amb_b or amb_a or _opaque(mb) or _opaque(ma):
        return False
    tb, ta = _templates(mb), _templates(ma)
    if not tb or not ta or set(tb) != set(ta):
        return False
    if any(before[tb[n][0]:tb[n][1]] != after[ta[n][0]:ta[n][1]] for n in tb):
        return False
    tests_b = _test_items(mb, list(tb.values()))
    tests_a = _test_items(ma, list(ta.values()))
    if tests_b is None or tests_a is None or len(tests_b) != len(tests_a):
        return False

    def names(masked, tests):
        out = []
        for s, e in tests:
            m = re.search(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", masked[s:e])
            if m is None:
                return None
            out.append(m.group(1))
        return out

    nb, na = names(mb, tests_b), names(ma, tests_a)
    if nb is None or nb != na or len(set(nb)) != len(nb):
        return False
    # changed top-level consts/statics PROVEN unreachable from templates and
    # invocations (same machinery as the fifth-shape const cut) are cut from the
    # byte-identical comparison too; the plain tests that read them are named
    # below, so a fixture edit cannot silently change an unchanged test.
    # Monotone vs main: main's comparison (tests only) runs FIRST; the const cut
    # is tried only when it fails, and its failure returns False as main did.
    cc_b: list = []
    cc_a: list = []
    rest_b = _rest(before, mb, tests_b)
    rest_a = _rest(after, ma, tests_a)
    if rest_b is None or rest_a is None or rest_b != rest_a:
        cc_b, cc_a = _unreached_changed_consts(before, after, mb, ma, tests_b, tests_a, cb, ca)
        rest_b = _rest(before, mb, tests_b + cc_b)
        rest_a = _rest(after, ma, tests_a + cc_a)
        if rest_b is None or rest_a is None or rest_b != rest_a:
            return False

    def skel(raw, spans, a, b):
        """The span with comments, and whitespace OUTSIDE string/char literals,
        removed; literal contents (inner whitespace included) are kept verbatim,
        so `"a b"` -> `"ab"` is a change. `spans` are the lexer's blanked spans."""
        cm = [(x, y) for x, y in spans if raw.startswith(("//", "/*"), x)]
        lit = [(x, y) for x, y in spans if not raw.startswith(("//", "/*"), x)]
        return "".join(
            raw[k] for k in range(a, b)
            if not any(x <= k < y for x, y in cm)
            and not (raw[k].isspace() and not any(x <= k < y for x, y in lit)))

    # a change proven to be whitespace / comments only is not a change here
    changed = [n for n, (a, b), (c, d) in zip(nb, tests_b, tests_a)
               if skel(before, sb, a, b) != skel(after, sa, c, d)]
    if not changed:
        return False

    def attrs(raw, masked, s, e):
        out = []
        for m in _ATTR_RE.finditer(masked, s, e):
            cl = _close(masked, m.end() - 1)
            if cl is None:
                return None
            out.append(re.sub(r"\s+", "", raw[m.start():cl + 1]))
        return out

    for n, (a, b), (c, d) in zip(nb, tests_b, tests_a):
        ab, aa = attrs(before, mb, a, b), attrs(after, ma, c, d)
        if ab is None or aa is None or ab != aa:
            return False  # an attribute (`#[cfg(any())]`, `#[ignore]`, ...) changed
    cob, coa = _const_items(mb), _const_items(ma)
    fb, fa = _fn_bodies(mb), _fn_bodies(ma)
    if cob is None or coa is None or fb is None or fa is None:
        return False
    ub = _unreferenced_items(before, mb, cob, fb, tests_b, cb)
    ua = _unreferenced_items(after, ma, coa, fa, tests_a, ca)
    if not all(n in ub and n in ua for n in changed):
        return False
    cut = {n for n, sp in cob.items() if sp in cc_b} | {n for n, sp in coa.items() if sp in cc_a}
    readers: set = set()
    if cut:  # every plain test that (transitively, through fns/consts) reads a cut const
        for raw, masked, consts, fns in ((before, mb, cob, fb), (after, ma, coa, fa)):
            by_name: dict = {}
            for n, (s, e) in consts.items():
                by_name.setdefault(n, []).append((s, e))
            for n, s, e in fns:
                by_name.setdefault(n, []).append((s, e))
            readers |= _readers_of(raw, masked, by_name, cut)
    return changed + [n for n in nb if n in readers and n not in changed]


def _readers_of(raw, masked, by_name, seeds):
    """Names (seeds included) whose item text mentions a name already reached:
    the transitive readers of `seeds` over top-level fn/const/static items."""
    seen, todo = set(seeds), list(seeds)
    while todo:
        hits = _ident_hits(raw, masked, todo.pop(), None)
        for m, sps in by_name.items():
            if m not in seen and any(s <= p < e for p in hits for s, e in sps):
                seen.add(m)
                todo.append(m)
    return seen


def _is_idc(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def _classify_spans(raw: str, spans):
    """(comment spans, ambiguous) from every blanked `(start, end)` span of the
    lexer. `ambiguous` is True when the lexer may disagree with rustc and no
    reading is trusted: a string / char / raw-string literal immediately followed
    by an identifier character (a literal SUFFIX: rustc reads `"a"r"\\"//"` as a
    suffixed string, the lexer as a raw string plus a comment), or a raw string
    whose `r` follows an identifier character or a quote other than as a lone
    `b` / `c` prefix; or a file start rustc strips before lexing, which the
    lexer does not: raw text starting with `#!` unless the very next character
    is `[` (nothing in between, so no comment or blank is modelled), frontmatter
    (`---` after optional leading whitespace), or a U+FEFF anywhere in the text.
    Block comments followed by a name are fine. The caller refuses every const
    cut on an ambiguous side. EXACTLY these cases are checked; any other way the
    hand-written lexer could disagree with rustc is NOT detected."""
    comments = [(a, b) for a, b in spans if raw.startswith(("//", "/*"), a)]
    n = len(raw)
    if raw.lstrip().startswith("---"):
        return comments, True
    if "﻿" in raw or (raw.startswith("#!") and raw[2:3] != "["):
        return comments, True
    for a, b in spans:
        if raw.startswith(("//", "/*"), a):
            continue
        if b < n and _is_idc(raw[b]):
            return comments, True
        if raw[a] == "r" and a > 0:
            p = raw[a - 1]
            lone_prefix = p in "bc" and (a < 2 or not (_is_idc(raw[a - 2]) or raw[a - 2] in "\"'"))
            if (_is_idc(p) or p in "\"'") and not lone_prefix:
                return comments, True
    return comments, False


def expand_or_untouched_is_safe(before: str, after: str, masked_b: str, masked_a: str,
                                comments_b=None, comments_a=None,
                                lex_ambiguous: bool = False) -> bool:
    """`comments_*` are the comment spans from `_mask_noncode(.., comments=[])`
    (the single lexer); None counts every raw-text name hit, comments included."""
    if len(before) != len(masked_b) or len(after) != len(masked_a):
        return False
    tb, ta = _templates(masked_b), _templates(masked_a)
    if not tb or ta is None:
        return False
    # head may only keep byte-identical base templates; a new template adds tests
    for name, (a, b) in ta.items():
        if name not in tb or after[a:b] != before[tb[name][0]:tb[name][1]]:
            return False
    spans_b, spans_a = list(tb.values()), list(ta.values())
    tests_b, tests_a = _test_items(masked_b, spans_b), _test_items(masked_a, spans_a)
    if tests_b is None or tests_a is None:
        return False
    items_b = Counter(_norm(before[a:b]) for a, b in tests_b)
    items_a = Counter(_norm(after[a:b]) for a, b in tests_a)
    if items_b - items_a:  # an existing plain test was removed or changed
        return False
    head_items = items_a - items_b  # new plain tests only
    if any("cfg" in masked_a[a:b] for a, b in tests_a):
        return False
    cut_b, cut_a = list(spans_b) + [(a, b) for a, b in tests_b], list(spans_a) + [(a, b) for a, b in tests_a]
    # kept (byte-identical) templates and invocations: their ORDER must not change
    kept_a = [(a, after[a:b]) for a, b in ta.values()]
    kept_b = [(tb[n][0], before[tb[n][0]:tb[n][1]]) for n in ta]
    inv_spans_b: list = []
    inv_spans_a: list = []
    for name, span in tb.items():
        inv_b = _invocations(masked_b, name, spans_b, name in ta)
        inv_a = _invocations(masked_a, name, spans_a, name in ta)
        if inv_b is None or inv_a is None:
            return False
        cut_b += [(s, e) for s, e, _, _ in inv_b]
        cut_a += [(s, e) for s, e, _, _ in inv_a]
        inv_spans_b += [(s, e) for s, e, _, _ in inv_b]
        inv_spans_a += [(s, e) for s, e, _, _ in inv_a]
        if name in ta:  # untouched
            kept_b += [(s, before[s:e]) for s, e, _, _ in inv_b]
            kept_a += [(s, after[s:e]) for s, e, _, _ in inv_a]
            continue
        if inv_a:  # template gone but an invocation of it remains
            return False
        rule = _rule(before, masked_b, span)
        if rule is None:
            return False
        for _, _, op, cl in inv_b:
            args = _args(before, masked_b, op, cl)
            exp = _expand(rule, args) if args is not None else None
            if exp is None or _hygiene_clash(rule, args):
                return False
            key = _norm(exp)
            if head_items.get(key, 0) <= 0:
                return False
            head_items[key] -= 1
    if [t for _, t in sorted(kept_b)] != [t for _, t in sorted(kept_a)]:
        return False  # a kept template/invocation was changed, added, dropped or reordered
    cc_b, cc_a = _unreached_changed_consts(
        before, after, masked_b, masked_a, tests_b, tests_a, comments_b, comments_a,
        lex_ambiguous)
    cut_b, cut_a = cut_b + cc_b, cut_a + cc_a
    lb, la = _rest(before, masked_b, cut_b), _rest(after, masked_a, cut_a)
    if lb is None or la is None:
        return False
    for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, lb, la, autojunk=False).get_opcodes():
        if tag == "equal":
            continue
        # the only change allowed outside templates / invocations / plain tests:
        # a single-line const or static whose name occurs exactly once (the
        # multi-line / referenced case was already cut above when proven)
        for lines, whole, rawtxt, cmts in ((lb[i1:i2], masked_b, before, comments_b),
                                           (la[j1:j2], masked_a, after, comments_a)):
            for ln in lines:
                cm = _CONST_LINE_RE.match(ln)
                if cm is None or lex_ambiguous or _opaque(whole):
                    return False
                # the name as an identifier anywhere in the RAW text (string
                # literals included, comments excluded) occurs only at the item
                if len(_ident_hits(rawtxt, whole, cm.group(1), cmts)) != 1:
                    return False
    lost = weakening_callassert.call_losses(before, masked_b, after, masked_a)
    return lost is not None and not lost


_CONST_ITEM_RE = re.compile(
    r"(?<![\w$])(?:pub(?:\s*\([^()]*\))?\s+)?(?:const|static)\s+(?:mut\s+)?([A-Za-z_]\w*)\s*:")
# ALLOWLIST precondition for every const cut (`_opaque`, on the masked code of
# BOTH sides). Refused: `r#`; an out-of-file `mod x;`; `#[macro_use]`; a call
# `$ident!` (a template parameter used as a macro); a macro call `ident!` /
# `path::ident!` whose final ident is not a std macro below (bare, or through a
# std/core/alloc path), not a same-file `macro_rules!` that is defined BEFORE
# its first call, and not `json!` imported from / called through `serde_json`;
# an `extern crate`; an inline or out-of-file `mod` named std/core/alloc/
# serde_json; a `use` body that does not parse into leaf paths (`_use_leaves`:
# leading `::` stripped, nested `{..}` expanded, `self` resolved), and, per
# LEAF (rooted is decided per leaf, not per statement), a leaf rooted outside
# std/core/alloc that is a glob (`*`), has an `as` alias, names an allowlisted
# or same-file macro, or (unless rooted at serde_json) imports a name the file
# uses as a macro call, in an attribute / derive, or `json`; a bare
# `std`/`core`/`alloc` leaf with an alias; any attribute whose first path segment is not
# in `_ATTRS` (a `::` path such as `#[foo::test]`, `$meta`, `path`, ... all
# refuse) and any `derive` of a non-std trait. The scans are regexes over
# masked text (comments and literals blanked), so a macro name split from its
# `!` by a comment is seen as `ident !`. NOT checked: calls the regexes miss,
# what an external macro that is never called does, and a Cargo.toml
# dependency rename (`package = "evil"`) that makes `serde_json` or `std`-like
# names point at another crate, a parent module's `#[macro_use] mod` and a
# crate-root `#[macro_use] extern crate` (textual-scope leaks from OUTSIDE this
# file) -- all invisible to a file-level check. Also refused: `$crate`
# (`_CRATE_VAR_RE`) and any non-ASCII character in the masked code. A same-file
# macro's body is file text, so a name used in it is an occurrence like any
# other.
_OPAQUE_RE = re.compile(r"\bmod\s+[A-Za-z_]\w*\s*;|#\s*!?\s*\[\s*macro_use\b|(?<![\w])r#")
_STD_MACROS = frozenset(
    "assert assert_eq assert_ne debug_assert debug_assert_eq debug_assert_ne "
    "format format_args vec panic println print eprintln eprint write writeln "
    "matches unreachable todo unimplemented dbg concat stringify include_str "
    "env line file column cfg".split())
_STD_ROOTS = frozenset(("std", "core", "alloc"))
_MACRO_CALL_RE = re.compile(
    r"(?<![\w$])((?:::\s*)?(?:[A-Za-z_]\w*\s*::\s*)*)([A-Za-z_]\w*)\s*!(?!=)")
_CRATE_VAR_RE = re.compile(r"\$\s*crate\b")
_EXTERN_CRATE_RE =re.compile(r"\bextern\s+crate\b")
_ROOT_MOD_RE = re.compile(r"\bmod\s+(?:std|core|alloc|serde_json)\b")
_PARAM_CALL_RE = re.compile(r"\$\s*[A-Za-z_]\w*\s*!(?!=)")
_ATTRS = frozenset(
    "test ignore should_panic allow warn deny expect cfg cfg_attr derive doc "
    "inline must_use".split())
_STD_DERIVES = frozenset(
    "Debug Clone Copy PartialEq Eq PartialOrd Ord Hash Default".split())
_ATTR_RE = re.compile(r"#\s*!?\s*\[")
_USE_STMT_RE = re.compile(r"\buse\b([^;]*);")
# a keyword followed by the unary `!` operator is not a macro call
_KEYWORDS = frozenset(
    "if while return match in else let break continue yield await mut as move "
    "loop for where unsafe".split())


_USE_TOKEN_RE = re.compile(r"\s*(::|[A-Za-z_]\w*|[{},*])")


def _use_leaves(body: str):
    """Leaf paths of a `use` body: [(segments, alias_or_None, is_glob)] with a
    leading `::` stripped, nested `{..}` expanded and a trailing `self` resolved
    to its parent. None when the body does not parse completely (unbalanced
    braces, stray characters, empty tree) -- the caller treats that as opaque."""
    toks, pos, body = [], 0, body.rstrip()
    while pos < len(body):
        m = _USE_TOKEN_RE.match(body, pos)
        if m is None:
            return None
        toks.append(m.group(1))
        pos = m.end()

    def tree(i, prefix):
        if i < len(toks) and toks[i] == "::":
            i += 1
        segs = []
        while True:
            t = toks[i]
            if t == "{":
                i += 1
                out = []
                while True:
                    if toks[i] == "}":
                        return (out, i + 1) if out else None
                    sub = tree(i, prefix + segs)
                    if sub is None:
                        return None
                    out += sub[0]
                    i = sub[1]
                    if toks[i] == ",":
                        i += 1
                    elif toks[i] != "}":
                        return None
            if t == "*":
                return [(prefix + segs, None, True)], i + 1
            if not re.match(r"[A-Za-z_]", t):
                return None
            segs.append(t)
            i += 1
            if i < len(toks) and toks[i] == "::":
                i += 1
                continue
            alias = None
            if i < len(toks) and toks[i] == "as":
                alias = toks[i + 1]
                i += 2
            full = prefix + segs
            if full[-1] == "self" and len(full) > 1:
                full = full[:-1]
            return [(full, alias, False)], i

    try:
        res = tree(0, [])
    except IndexError:
        return None
    if res is None or res[1] != len(toks):
        return None
    return res[0]


def _opaque(masked: str) -> bool:
    """True when the file's code is not provably limited to allowlisted macros
    (see `_OPAQUE_RE`); every const cut is refused then."""
    if _OPAQUE_RE.search(masked) or _PARAM_CALL_RE.search(masked):
        return True
    if _CRATE_VAR_RE.search(masked) or any(ord(c) > 127 for c in masked):
        return True  # `$crate` paths; non-ASCII code (look-alike / invisible idents)
    defs: dict = {}
    for m in re.finditer(r"\bmacro_rules\s*!\s*([A-Za-z_]\w*)", masked):
        defs[m.group(1)] = min(m.start(), defs.get(m.group(1), m.start()))
    if _EXTERN_CRATE_RE.search(masked) or _ROOT_MOD_RE.search(masked):
        return True
    # names a non-std `use` must not import: any macro called as `name!`, any
    # attribute / derive name the file uses, and `json`
    used = {"json"}
    for m in _MACRO_CALL_RE.finditer(masked):
        used.update(_IDENT_RE.findall(m.group(1)))  # call path prefixes
    used.update(m.group(2)for m in _MACRO_CALL_RE.finditer(masked))
    for m in _ATTR_RE.finditer(masked):
        cl = _close(masked, m.end() - 1)
        if cl is not None:
            used.update(_IDENT_RE.findall(masked[m.end():cl]))
    json_ok = False
    for m in _USE_STMT_RE.finditer(masked):
        leaves = _use_leaves(m.group(1))
        if not leaves:
            return True  # unparsable (or empty) use tree: undetermined
        for segs, alias, glob in leaves:
            root = segs[0]
            if root in _STD_ROOTS:
                if len(segs) == 1 and (alias or glob):
                    return True  # a bare std/core/alloc leaf that is aliased or globbed
                continue
            if glob or alias:
                return True
            # a foreign path must not re-introduce an allowlisted root name
            # (`use evil::std;`, `use {super::serde_json};`), and a serde_json
            # path must not lead to std/core/alloc
            if (root != "serde_json" and ({"serde_json"} | _STD_ROOTS).intersection(segs)) or (
                    root == "serde_json" and _STD_ROOTS.intersection(segs)):
                return True
            if _STD_MACROS.intersection(segs) or set(defs).intersection(segs):
                return True
            if root != "serde_json" and used.intersection(segs[1:] or segs):
                return True
            if root == "serde_json" and "json" in segs:
                json_ok = True
    for m in _MACRO_CALL_RE.finditer(masked):
        path = re.findall(r"[A-Za-z_]\w*", m.group(1))
        name = m.group(2)
        if name == "macro_rules" or (not path and name in _KEYWORDS):
            continue
        if path:
            if (path[0] in _STD_ROOTS and name in _STD_MACROS) or (
                    path == ["serde_json"] and name == "json"):
                continue
            return True
        if name in _STD_MACROS or (name == "json" and json_ok):
            continue
        if name in defs and m.start() > defs[name]:
            continue
        return True
    for m in _ATTR_RE.finditer(masked):
        op = m.end() - 1
        cl = _close(masked, op)
        if cl is None:
            return True
        inner = masked[op + 1:cl]
        am = re.match(r"\s*([A-Za-z_]\w*)\s*(::)?", inner)
        if am is None or am.group(2) or am.group(1) not in _ATTRS:
            return True
        if am.group(1) in ("cfg", "cfg_attr") and "::" in inner:
            return True
        for dm in re.finditer(r"\bderive\s*\(([^)]*)\)", inner):
            if not set(re.findall(r"[A-Za-z_]\w*", dm.group(1))) <= _STD_DERIVES:
                return True
        if am.group(1) == "cfg_attr":
            tail = inner.split(",", 1)[1] if "," in inner else ""
            if not set(re.findall(r"[A-Za-z_]\w*", tail)) <= (_ATTRS | _STD_DERIVES):
                return True
    return False



_IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def _const_items(masked: str):
    """{name: (start, end_exclusive)} of `const`/`static` items (masked text, so
    `;` inside literals is invisible), or None on a duplicate name or an item
    that cannot be delimited."""
    out: dict = {}
    for m in _CONST_ITEM_RE.finditer(masked):
        depth, end = 0, None
        for i in range(m.end(), len(masked)):
            c = masked[i]
            if c in _OPEN:
                depth += 1
            elif c in _CLOSE:
                depth -= 1
                if depth < 0:
                    return None
            elif c == ";" and depth == 0:
                end = i + 1
                break
        if end is None or m.group(1) in out:
            return None
        out[m.group(1)] = (m.start(), end)
    return out


def _unreached_changed_consts(before, after, masked_b, masked_a, tests_b, tests_a,
                              comments_b=None, comments_a=None, lex_ambiguous=False):
    """Spans (base list, head list) of top-level `const`/`static` items, of ANY
    length, whose text changed and which are PROVEN unreferenced: every
    occurrence of the name, outside its own item, sits in a plain `#[test]` fn or
    in another top-level fn/const/static item that is itself proven unreferenced
    (`_unreferenced_items`, on both sides). Any other occurrence -- a `use`
    alias, a struct/enum/type/impl/trait item, a macro invocation or template,
    the name inside a string literal (inline `{NAME}` capture; `_ident_hits`
    reads the RAW text, comments excluded), a nested fn -- means no cut.
    The proof is "no GENERATED test reads it" (plain tests may read it -- that
    is the point), not "no test reads it". ALLOWLIST precondition (`_opaque`):
    the file's masked code must pass `_opaque` (rules listed above `_STD_MACROS`
    in this module: no `r#` / out-of-file `mod` / `macro_use` / `$ident!`;
    every macro call the regex SEES must be a std allowlist macro, an earlier same-file `macro_rules!` or
    serde_json `json!`; restricted `use`; attribute allowlist); anything else
    refuses every cut. The macro-call and attribute scans are regexes over
    masked text, not a parser; `$crate` and non-ASCII code refuse too. LIMITS
    (not proven): a Cargo.toml dependency rename (`package = "evil"`) behind
    `serde_json`, a parent module's `#[macro_use] mod` and a crate-root
    `#[macro_use] extern crate` leaking macros into this file, all invisible
    at file level;
    a std macro name
    shadowed by a same-file `macro_rules!` of that name (its body is file text,
    so a use of the const inside it is still an occurrence), a name built from
    pieces at expansion time by an allowlisted macro, and a top-level fn
    reached only by a mechanism that never writes its name (e.g.
    `#[ctor]`-style attribute registration). An
    undeterminable item (duplicate or undelimitable) answers no span, so the
    caller keeps refusing."""
    if lex_ambiguous or _opaque(masked_b) or _opaque(masked_a):
        return [], []
    cb, ca = _const_items(masked_b), _const_items(masked_a)
    fb, fa = _fn_bodies(masked_b), _fn_bodies(masked_a)
    if cb is None or ca is None or fb is None or fa is None:
        return [], []
    changed = [n for n in cb if n in ca and before[cb[n][0]:cb[n][1]] != after[ca[n][0]:ca[n][1]]]
    if not changed:
        return [], []
    ub = _unreferenced_items(before, masked_b, cb, fb, tests_b, comments_b)
    ua = _unreferenced_items(after, masked_a, ca, fa, tests_a, comments_a)
    safe = [n for n in changed if n in ub and n in ua]
    return [cb[n] for n in safe], [ca[n] for n in safe]


def _depth_at(masked: str) -> list:
    depth, out = 0, []
    for c in masked:
        out.append(depth)
        if c in _OPEN:
            depth += 1
        elif c in _CLOSE:
            depth -= 1
    return out


def _ident_hits(raw: str, masked: str, name: str, comments):
    """Start offsets of `name` as a whole identifier: the UNION of (1) hits in
    the masked text (code) and (2) hits anywhere in the raw text that lie
    outside `comments` (string literals: an inline `{NAME}` capture hides
    there). `comments` comes from the single lexer `_mask_noncode`; None means
    unknown and every raw hit counts. GUARANTEE: only that the masked (code)
    hits are never dropped; a lexer desync can still HIDE a raw hit by
    misplacing a comment span. That is why callers refuse every const cut when
    `_classify_spans` reports an ambiguous lex -- the lexer is not trusted past
    what that function checks."""
    pat = r"(?<![\w$])" + re.escape(name) + r"(?!\w)"
    cs = comments or []
    hits = {m.start() for m in re.finditer(pat, masked)}
    hits.update(m.start() for m in re.finditer(pat, raw)
                if not any(a <= m.start() < b for a, b in cs))
    return sorted(hits)


def _unreferenced_items(raw, masked, consts, fns, tests, comments=None):
    """Names of top-level (depth 0) const/static/fn items every occurrence of
    which, outside the item's own span, sits inside another item of this same
    set -- plain `#[test]` fns included, as items whose own name must also be
    unreferenced (greatest fixpoint: start with all items, drop one while any
    occurrence is elsewhere). `elsewhere` is anything outside those live
    spans: a `use`, struct/enum/type/impl/trait item, a macro invocation or
    template body (`lazy_static!`, `macro_rules!`), a nested fn (these block
    only when they are not inside a live or test span), or the name inside a
    string literal (searched in the RAW text, where masking hides it; comments
    are excluded using the spans the caller took from the single lexer
    `_mask_noncode`; masked-text code hits are always kept)."""
    depth = _depth_at(masked)
    spans: dict = {}
    # plain #[test] fns are items too: an occurrence inside a test is a safe
    # sink only while that test's own name occurs nowhere outside it (a template
    # calling a test fn by name makes it live).
    for s, e in tests:
        fm = re.search(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", masked[s:e])
        if fm is None or depth[s] != 0:
            continue
        spans.setdefault(fm.group(1), []).append((s, e))
    for n, (s, e) in consts.items():
        if depth[s] == 0:
            spans.setdefault(n, []).append((s, e))
    for n, s, e in fns:
        if depth[s] == 0:
            spans.setdefault(n, []).append((s, e))
    occ: dict = {}
    for n in spans:
        occ[n] = _ident_hits(raw, masked, n, comments)
    live = set(spans)
    changed = True
    while changed:
        changed = False
        for n in sorted(live):
            own = spans[n]
            for p in occ[n]:
                if any(s <= p < e for s, e in own):
                    continue
                if any(s <= p < e for m in live if m != n for s, e in spans[m]):
                    continue
                live.discard(n)
                changed = True
                break
    return live


def _fn_bodies(masked: str):
    """[(fn name, start, end_exclusive)] or None when a body cannot be delimited."""
    out = []
    for m in re.finditer(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", masked):
        br = masked.find("{", m.end())
        if br == -1:
            continue
        end = _close(masked, br)
        if end is None:
            return None
        out.append((m.group(1), m.start(), end + 1))
    return out


def _fn_texts(raw: str, masked: str):
    """Counter of (fn name, raw text of the fn with its body) for every `fn` with
    a body in the item; None when a body cannot be delimited."""
    out: Counter = Counter()
    for m in re.finditer(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", masked):
        br = masked.find("{", m.end())
        if br == -1:
            continue
        end = _close(masked, br)
        if end is None:
            return None
        out[(m.group(1), raw[m.start():end + 1])] += 1
    return out


def guard_item_edit(item_edit_ok, masked_before: str):
    """Wrap the `item_edit_ok` of `template_invocation_edit_is_safe` (an in-body
    edit of one changed helper fn, accepted when it holds no assert-family
    macro): in a file with `macro_rules!` templates, refuse the edit when the
    name of a fn whose text CHANGED in the item occurs as an identifier inside
    ANY template body of the base (unchanged fns of the item do not count) --
    `assert!(helper($v))` is then weakened by editing `helper`, which that
    shape cannot see. Not covered here: an edit of a helper the template
    reaches only through another fn, or one used only by plain tests.
    Templates that cannot be delimited refuse every edit."""
    tpl = _templates(masked_before)

    def ok(raw_b: str, raw_a: str, masked_b: str, masked_a: str) -> bool:
        if tpl is None:
            return False
        words: set = set()
        for a, b in tpl.values():
            words.update(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", masked_before[a:b]))
        fb, fa = _fn_texts(raw_b, masked_b), _fn_texts(raw_a, masked_a)
        if fb is None or fa is None:
            return False
        names = {n for n, _ in list((fb - fa).elements()) + list((fa - fb).elements())}
        if names & words:
            return False
        return item_edit_ok(raw_b, raw_a, masked_b, masked_a)
    return ok


def changed_fn_hits_template(raw_b: str, raw_a: str, masked_b: str, masked_a: str) -> bool:
    """True when, in a file with `macro_rules!` templates, a fn whose RAW text
    (literals and comments included) changed between base and head has its name
    as an identifier in a template body of either side -- or when that cannot
    be determined. The caller refuses the 3rd/4th shapes then: they accept an
    edit of an assert-free fn body, which is exactly how `expected()` in
    `assert_eq!(out($v), expected())` is weakened. A file without templates
    answers False (the shapes already require templates)."""
    tb, ta = _templates(masked_b), _templates(masked_a)
    fb, fa = _fn_texts(raw_b, masked_b), _fn_texts(raw_a, masked_a)
    if tb is None or ta is None or fb is None or fa is None:
        return True
    words: set = set()
    for masked, tpl in ((masked_b, tb), (masked_a, ta)):
        for a, b in tpl.values():
            words.update(re.findall(r"[A-Za-z_][A-Za-z0-9_]*", masked[a:b]))
    names = {n for n, _ in list((fb - fa).elements()) + list((fa - fb).elements())}
    return bool(names & words)
