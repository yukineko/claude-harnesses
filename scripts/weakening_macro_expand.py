"""Two proven-safe shapes for an integration test file holding `macro_rules!`
test templates (user ruling 2026-12-06; RED repro
scripts/test_check_test_weakening_macro_expand_safe_shapes_20261206.py).

Used by `scripts/check-test-weakening.py` (`scan`), which otherwise refuses any
change to such a file (exit 2) because removed generated tests cannot be ruled
out. `expand_or_untouched_is_safe` returns True only when, per macro defined in
the BASE file, one of these holds, and nothing else changed except simple
non-test lines:

  untouched  the template is byte-identical at HEAD and its invocations (raw
             text, multiset) are byte-identical.
  expanded   the template is gone at HEAD, no invocation of it remains, the
             template is a single restricted rule, and every base invocation,
             textually expanded, equals (token-normalised) a distinct plain
             `#[test]` fn that HEAD gained (the same name and the same body).

Everything else returns False, and the caller keeps its Undetermined answer:
a new or changed template, a changed / added / removed invocation, an
expansion with no matching plain test (N-1 expansions), an argument that is
not a single word token (so no precedence question arises), repetitions,
several rules, unmatched or overlapping spans, any `{` `}` `#` `mod` `fn` ...
in the remaining diff, or an assertion-style call lost. Not being able to
prove the shape is never a pass. The ordinary count findings still run
afterwards on the same file.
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
_TOKEN_RE = re.compile(r'"(?:\\.|[^"\\])*"|\w+|[^\w\s]', re.S)
_REST_FORBIDDEN_RE = re.compile(r"[{}#]|\b(?:mod|macro_rules|cfg|fn|impl|trait|extern)\b")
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


def _inside(pos: int, spans) -> bool:
    return any(a <= pos < b for a, b in spans)


def _invocations(masked: str, name: str, tpl_spans):
    """[(start, end_exclusive, open_idx, close_idx)] of `name!(..)` outside every
    template span, or None when one cannot be delimited or lies inside a
    template."""
    out = []
    pat = re.compile(r"(?<![\w$])" + re.escape(name) + r"\s*!\s*([(\[{])")
    for m in pat.finditer(masked):
        if _inside(m.start(), tpl_spans):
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


def _skeleton(masked: str, spans) -> str | None:
    spans = sorted(spans)
    out, last = [], 0
    for a, b in spans:
        if a < last:
            return None
        out.append(masked[last:a])
        out.append("\n")
        last = b
    out.append(masked[last:])
    return "".join(out)


def expand_or_untouched_is_safe(before: str, after: str, masked_b: str, masked_a: str) -> bool:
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
    head_items = Counter(_norm(after[a:b]) for a, b in tests_a)
    head_items.subtract(Counter(_norm(before[a:b]) for a, b in tests_b))
    cut_b, cut_a = list(spans_b) + [(a, b) for a, b in tests_b], list(spans_a) + [(a, b) for a, b in tests_a]
    for name, span in tb.items():
        inv_b = _invocations(masked_b, name, spans_b)
        inv_a = _invocations(masked_a, name, spans_a)
        if inv_b is None or inv_a is None:
            return False
        cut_b += [(s, e) for s, e, _, _ in inv_b]
        cut_a += [(s, e) for s, e, _, _ in inv_a]
        if name in ta:  # untouched
            if Counter(before[s:e] for s, e, _, _ in inv_b) != Counter(after[s:e] for s, e, _, _ in inv_a):
                return False
            continue
        if inv_a:  # template gone but an invocation of it remains
            return False
        rule = _rule(before, masked_b, span)
        if rule is None:
            return False
        for _, _, op, cl in inv_b:
            args = _args(before, masked_b, op, cl)
            exp = _expand(rule, args) if args is not None else None
            if exp is None:
                return False
            key = _norm(exp)
            if head_items.get(key, 0) <= 0:
                return False
            head_items[key] -= 1
    skel_b, skel_a = _skeleton(masked_b, cut_b), _skeleton(masked_a, cut_a)
    if skel_b is None or skel_a is None:
        return False
    lb, la = skel_b.split("\n"), skel_a.split("\n")
    for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, lb, la, autojunk=False).get_opcodes():
        if tag == "equal":
            continue
        if _REST_FORBIDDEN_RE.search("\n".join(lb[i1:i2] + la[j1:j2])):
            return False
    lost = weakening_callassert.call_losses(before, masked_b, after, masked_a)
    return lost is not None and not lost
