"""Invocation counting for `macro_rules!` test templates (backlog 4f3da889).

Used by `scripts/check-test-weakening.py` (`scan`) to decide whether a change
to a Rust integration-test file that exists at the base and holds a
`macro_rules!` test template is PROVEN not to remove or weaken a generated
test. Anything this module cannot prove returns False, and the gate stays
Undetermined (exit 2): it widens the proven-safe set, it never decides a
verdict on its own.

Pure functions over a source text and its comment/literal-masked copy (the
gate's `_mask_noncode`, same length, same offsets), so this module needs
nothing from the gate except the `#[test]` attribute regex it is handed.

The proven-safe shape (`template_invocation_edit_is_safe`)
-----------------------------------------------------------
Split each side at bracket depth 0 into an element sequence: every top-level
invocation of a TEMPLATE (a top-level `macro_rules!` whose body holds a
`#[test]`) is one element keyed by the template name and the generated test's
name (see the subsequence rule below), and every other
top-level item between them (split on the masked text at depth 0 after `;` or
a closing `}`: the `macro_rules!` definitions themselves, other items,
non-template invocations, with any attributes they carry) is one element keyed
by its exact text. Comments between items belong to no element. The change is
proven safe only when ALL hold:

* both sides tokenise and balance;
* every `macro_rules!` is a top-level item, and every occurrence of a
  template's name followed by `!` is one of those top-level invocations,
  preceded by an item boundary (`;`, `}` or the start of the file) -- so no
  template is defined inside another macro, invoked from another macro's body
  or a fn body, reached through a path, or governed by an attribute;
* every template has exactly ONE arm, and its matcher uses only plain
  fragments (`ident`, `expr`, `literal`, `ty`, `path`, `lifetime`, `pat`,
  `pat_param`) and no repetition: an invocation's arguments then cannot select
  an arm without a `#[test]`, nor inject attributes or items into the test;
* the template set is the same on both sides;
* the base element sequence is a SUBSEQUENCE of the new one (matched
  greedily, so the verdict does not depend on how a line diff aligns closing
  braces -- backlog ed82c49b): every non-invocation element (so every
  template body, byte for byte) is unchanged and in order, no invocation is
  deleted, and each surviving invocation keeps its place. An invocation is
  matched by template AND generated test name (the `ident` argument the
  template uses as `fn $name`, `_invocation_key`), so its OTHER arguments may
  change; when that name cannot be read off, by its exact text, so it may not
  change. Dropping one invocation and adding another of the same template
  under a new name is a removal, never an argument edit;
* every INSERTED element is either a template invocation, or a plain
  top-level item `_is_safe_inserted_item` accepts (backlog 25b88447): a plain
  helper `fn` with no attribute, a `#[test] fn` (only `test` / `ignore` /
  `should_panic` attributes, the last two then counted by the ordinary
  findings), or a `#[cfg(test)] mod` -- each one balanced item, with no
  `macro_rules`/`macro_use`/inner attribute, under a name that occurs nowhere
  in the base (a `#[test] fn` may also reuse an existing generated test's
  name: rustc E0428, a loud failure). An inserted `macro_rules!` (a new or
  redefined template), a method added inside an existing `impl`, an item
  under any other attribute (`#[cfg(any())]`, ...) or any other inserted item
  is not proven. `//` and `///` comments are masked out, so adding or
  editing them between items changes no element; a comment that changes
  code on its line changes the element it is in.

  So one judgement covers helper fns, comments, inserted tests and
  invocation edits together, which the line-diff shape
  (`_only_proven_safe_line_changes`) cannot combine with invocation edits.

So per template the invocation count can only rise, and every generated test
still exists with the same body. What this does NOT see: an argument change
that weakens what the generated test checks (a different command string, a
different check ident, an `expr` argument that returns early). That is the
same "weakened in place" class the gate's module docstring already lists as
not detected.
"""

from __future__ import annotations

import re

_MACRO_DEF_RE = re.compile(r"macro_rules\s*!\s*([A-Za-z_][A-Za-z0-9_]*)\s*([({\[])")
_MACRO_RULES_RE = re.compile(r"\bmacro_rules\s*!")
_INVOKE_RE = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*!\s*([({\[])")
_TRAILING_SEMI_RE = re.compile(r"[ \t\r\n]*;")
_FRAGMENT_RE = re.compile(r"\$\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*([A-Za-z_][A-Za-z0-9_]*)")
_ARM_RE = re.compile(r"\s*([({\[])")
_ARROW_RE = re.compile(r"\s*=>\s*([({\[])")
_ARM_END_RE = re.compile(r"\s*;?\s*\Z")
_SAFE_FRAGMENTS = frozenset(
    {"ident", "expr", "literal", "ty", "path", "lifetime", "pat", "pat_param"}
)


def _close(masked: str, open_idx: int):
    """Index of the bracket closing the one at `open_idx` in MASKED text (no
    comments or literals left to confuse the count), or None if unbalanced."""
    depth = 0
    for k in range(open_idx, len(masked)):
        c = masked[k]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                return k
            if depth < 0:
                return None
    return None


def _top_level_items(masked: str):
    """`(kind, name, start, end, at_boundary)` for every top-level
    `macro_rules! name {...}` ("def") and `name!(...)` ("inv"), in order, or
    None when the text does not balance."""
    items = []
    depth = 0
    i = 0
    n = len(masked)
    while i < n:
        c = masked[i]
        if c in "([{":
            depth += 1
            i += 1
            continue
        if c in ")]}":
            depth -= 1
            if depth < 0:
                return None
            i += 1
            continue
        word_start = (c.isalpha() or c == "_") and (
            i == 0 or not (masked[i - 1].isalnum() or masked[i - 1] == "_")
        )
        if depth == 0 and word_start:
            for kind, rx in (("def", _MACRO_DEF_RE), ("inv", _INVOKE_RE)):
                m = rx.match(masked, i)
                if not m:
                    continue
                close = _close(masked, m.end() - 1)
                if close is None:
                    return None
                end = close + 1
                semi = _TRAILING_SEMI_RE.match(masked, end)
                if semi:
                    end = semi.end()
                prev = masked[:i].rstrip()
                items.append((kind, m.group(1), i, end, not prev or prev[-1] in ";}"))
                i = end
                break
            else:
                while i < n and (masked[i].isalnum() or masked[i] == "_"):
                    i += 1
            continue
        i += 1
    if depth != 0:
        return None
    return items


_COMMA_MATCHER_RE = re.compile(
    r"\s*\$\s*\w+\s*:\s*\w+(?:\s*,\s*\$\s*\w+\s*:\s*\w+)*\s*,?\s*\Z")
_FN_META_RE = re.compile(r"\bfn\s+\$\s*([A-Za-z_][A-Za-z0-9_]*)")


_COLON_FIRST_MATCHER_RE = re.compile(
    r"\s*\$\s*\w+\s*:\s*ident\s*:\s*\$\s*\w+\s*:\s*\w+"
    r"(?:\s*,\s*\$\s*\w+\s*:\s*\w+)*\s*,?\s*\Z")


_ARM_SEP_RE = re.compile(r"\s*;?\s*")
_IGNORING_BODY_RE = re.compile(r"\b(?:ignore|should_panic)\b")


def _multi_plain_arms(inner: str):
    """Several-arm template (`(m1) => {b1}; (m2) => {b2}`): `(True, pos)` with
    `pos == ("arms", idx, argcs)` only when EVERY arm has only
    `_SAFE_FRAGMENTS` and no repetition, exactly one `fn $x` whose `$x` is an
    `ident` fragment at the same comma position `idx` of the leading
    all-fragment arguments in every arm, and at least one arm is a pure comma
    list of fragments whose body neither ignores nor should_panics. `argcs` are
    the argument counts of those pure arms: an invocation with any other
    argument count (it selects an arm with extra literal tokens, e.g.
    `ignore = $why`) gets its exact text as key (`_invocation_key`), so it can
    never change. `(False, None)` when anything is not so."""
    k, arms = 0, []
    while True:
        a = _ARM_RE.match(inner, k)
        if not a:
            return False, None
        mc = _close(inner, a.end() - 1)
        if mc is None:
            return False, None
        arrow = _ARROW_RE.match(inner, mc + 1)
        if not arrow:
            return False, None
        bc = _close(inner, arrow.end() - 1)
        if bc is None:
            return False, None
        arms.append((inner[a.end():mc], inner[arrow.end():bc]))
        sep = _ARM_SEP_RE.match(inner, bc + 1)
        k = sep.end()
        if k >= len(inner):
            break
    idxs, argcs = set(), set()
    for matcher, body in arms:
        frags = _FRAGMENT_RE.findall(matcher)
        if matcher.count("$") != len(frags):
            return False, None
        if not all(spec in _SAFE_FRAGMENTS for _, spec in frags):
            return False, None
        metas = _FN_META_RE.findall(body)
        if len(metas) != 1:
            return False, None
        idx = [i for i, (v, spec) in enumerate(frags) if v == metas[0] and spec == "ident"]
        if len(idx) != 1:
            return False, None
        lead = 0
        for tok in _split_commas(matcher):
            if not re.fullmatch(r"\s*\$\s*\w+\s*:\s*\w+\s*", tok):
                break
            lead += 1
        if idx[0] >= lead:
            return False, None
        idxs.add(idx[0])
        if _COMMA_MATCHER_RE.match(matcher) and not _IGNORING_BODY_RE.search(body):
            argcs.add(len(frags))
    if len(idxs) != 1 or not argcs:
        return False, None
    return True, ("arms", idxs.pop(), frozenset(argcs))


def _split_commas(text: str):
    """`text` split at its depth-0 commas (a trailing empty piece is dropped)."""
    out, depth, start = [], 0, 0
    for i, c in enumerate(text):
        depth += (c in "([{") - (c in ")]}")
        if c == "," and depth == 0:
            out.append(text[start:i])
            start = i + 1
    if text[start:].strip():
        out.append(text[start:])
    return out


def _single_plain_arm(masked_def: str, colon: bool = False, multi: bool = False):
    """For a masked `macro_rules! name { (matcher) => { body } }` with exactly
    one arm whose matcher holds only `_SAFE_FRAGMENTS` and no repetition:
    `(True, pos)`, where `pos` is the index of the comma-separated `ident`
    argument that names the generated `fn $x` -- or None when that cannot be
    read off (several `fn $..`, a matcher that is not a plain comma list).
    `(False, None)` for any other template."""
    m = _MACRO_DEF_RE.match(masked_def)
    if not m:
        return False, None
    outer_close = _close(masked_def, m.end() - 1)
    if outer_close is None:
        return False, None
    inner = masked_def[m.end():outer_close]
    a = _ARM_RE.match(inner)
    if not a:
        return False, None
    matcher_close = _close(inner, a.end() - 1)
    if matcher_close is None:
        return False, None
    matcher = inner[a.end():matcher_close]
    arrow = _ARROW_RE.match(inner, matcher_close + 1)
    if not arrow:
        return False, None
    body_close = _close(inner, arrow.end() - 1)
    if body_close is not None and multi and not _ARM_END_RE.match(inner, body_close + 1):
        return _multi_plain_arms(inner)
    if body_close is None or not _ARM_END_RE.match(inner, body_close + 1):
        return False, None
    frags = _FRAGMENT_RE.findall(matcher)
    if matcher.count("$") != len(frags):
        return False, None  # `$(` repetition, or a `$` this parser did not read
    if not all(spec in _SAFE_FRAGMENTS for _, spec in frags):
        return False, None
    metas = _FN_META_RE.findall(inner[arrow.end():body_close])
    pos = None
    if _COMMA_MATCHER_RE.match(matcher) and len(metas) == 1:
        idx = [k for k, (v, spec) in enumerate(frags) if v == metas[0] and spec == "ident"]
        pos = idx[0] if len(idx) == 1 else None
    elif colon and len(metas) == 1 and _COLON_FIRST_MATCHER_RE.match(matcher):
        # `($name:ident: $u:expr, ...)`: the generated test's name is the first
        # argument, closed by a literal `:` (read by `_invocation_key`).
        if frags[0][0] == metas[0] and frags[0][1] == "ident":
            pos = "colon"
    return True, pos


def _comment_start_or_unsure(raw: str, s: int, e: int) -> bool:
    """False ONLY when every `//` / `/*` in `raw[s:e]` was proven to sit inside
    a plain `"..."` string literal (backslash escapes honoured). True when a
    comment start occurs outside every string, and also whenever the scan
    cannot be sure (a `'` -- char literal or lifetime -- a raw-string opener
    `r"` / `r#`, or an unterminated string): fail closed to the old reading."""
    i, end = s, min(e, len(raw))
    while i < end:
        c = raw[i]
        if c == "/" and raw[i + 1:i + 2] in ("/", "*"):
            return True
        if c == "'":
            return True
        if c == '"':
            if i > s and raw[i - 1] in "r#":
                return True
            j = i + 1
            while j < end and raw[j] != '"':
                j += 2 if raw[j] == "\\" else 1
            if j >= end:
                return True
            i = j
        elif c == "r" and raw[i + 1:i + 2] == "#":
            return True
        i += 1
    return False


def _invocation_key(raw: str, masked: str, s: int, e: int, name: str, pos):
    """Diff key of one template invocation: `("inv", template, test_name)` when
    the argument at `pos` (split at depth-0 commas of the masked argument list)
    is a bare identifier -- the name of the generated test -- so its OTHER
    arguments may change; otherwise its exact text, so it may not change at
    all. Removing one invocation and adding another of the same template under
    a different test name is therefore a removal, not an argument edit."""
    # #2087: a comment inside the invocation span (visible as a raw `//` / `/*`
    # that the masked text blanked) can hide or swallow argument text under a
    # textual reading, so such an invocation is keyed by its EXACT text: any
    # change to it is a removal, never an "other argument edit".
    # Backlog 130b35c7: a `/*` / `//` INSIDE a plain string literal argument
    # (`"cat > {DIR}/src/*.rs"`) is blanked too, but is not a comment; only a
    # start outside every string, or one the scan cannot place, counts.
    if any(raw[i] == "/" and masked[i] != "/" and raw[i + 1:i + 2] in ("/", "*")
           for i in range(s, min(e, len(raw)) - 1)) and _comment_start_or_unsure(raw, s, e):
        pos = None
    if pos is not None:
        m = _INVOKE_RE.match(masked, s)
        close = _close(masked, m.end() - 1) if m else None
        if close is not None and pos == "colon":
            # name = the text up to the first `:` (not `::`); it must be a
            # bare identifier, else the key is the exact text (fail closed).
            c0 = masked.find(":", m.end(), close)
            if c0 != -1 and masked[c0 + 1:c0 + 2] != ":":
                nm = raw[m.end():c0].strip()
                if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", nm):
                    return ("inv", name, nm)
        elif close is not None:
            args, depth, start = [], 0, m.end()
            for k in range(m.end(), close):
                c = masked[k]
                depth += (c in "([{") - (c in ")]}")
                if c == "," and depth == 0:
                    args.append(raw[start:k].strip())
                    start = k + 1
            args.append(raw[start:close].strip())
            if isinstance(pos, tuple):  # multi-arm: only a proven argument count
                _, idx, argcs = pos
                if len(args) in argcs and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", args[idx]):
                    return ("inv", name, args[idx])
            elif pos < len(args) and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", args[pos]):
                return ("inv", name, args[pos])
    return ("inv", name, raw[s:e].strip())


def _elements(raw: str, masked: str, test_attr_re):
    """`(templates, elements)` for one side, or None when unprovable."""
    items = _top_level_items(masked)
    if items is None:
        return None
    defs = [it for it in items if it[0] == "def"]
    if len(_MACRO_RULES_RE.findall(masked)) != len(defs):
        return None  # a macro_rules! that is not a top-level item (nested)
    templates = {}
    name_pos = {}
    for _, name, s, e, _b in defs:
        if test_attr_re.search(masked[s:e]):
            ok, name_pos[name] = _single_plain_arm(masked[s:e], colon=True, multi=True)
            if name in templates or not ok:
                return None
            templates[name] = raw[s:e]
    invs = [it for it in items if it[0] == "inv" and it[1] in templates]
    for name in templates:
        occurrences = len(re.findall(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"\s*!", masked))
        own = [it for it in invs if it[1] == name]
        if occurrences != len(own) or not all(it[4] for it in own):
            return None
    elements = []
    pos = 0
    for _, name, s, e, _b in invs + [(None, None, len(raw), len(raw), True)]:
        items = _items_in(raw, masked, pos, s)
        if items is None:
            return None
        elements.extend((("other", text), m) for text, m in items)
        if name is not None:
            elements.append((_invocation_key(raw, masked, s, e, name, name_pos[name]), None))
        pos = e
    return templates, elements


def _items_in(raw: str, masked: str, a: int, b: int):
    """`(raw_text, masked_text)` of each top-level item in `[a, b)`, split on
    the MASKED text at depth 0 after a `;` or a closing `}` (plus one trailing
    `;`), or None when the stretch does not balance. Text that masking blanks
    (comments) between items belongs to no item."""
    out = []
    depth = 0
    start = None
    k = a
    while k < b:
        c = masked[k]
        if start is None and not c.isspace():
            start = k
        end = None
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return None
            if depth == 0 and c == "}":
                end = k + 1
                semi = _TRAILING_SEMI_RE.match(masked, end)
                if semi and semi.end() <= b:
                    end = semi.end()
        elif c == ";" and depth == 0:
            end = k + 1
        if end is not None and start is not None:
            out.append((raw[start:end].strip(), masked[start:end]))
            start = None
            k = end
            continue
        k += 1
    if depth != 0:
        return None
    if start is not None:
        out.append((raw[start:b].strip(), masked[start:b]))
    return out


# An inserted helper must be exactly one plain `fn` item: no attribute in front
# (an attribute such as a constructor hook could run code before every test),
# nothing after its body.
_PLAIN_FN_RE = re.compile(
    r"\A(?:pub(?:\s*\([^()]*\))?\s+)?(?:(?:const|async|unsafe)\s+)*fn\s+"
    r"([A-Za-z_][A-Za-z0-9_]*)\b"
)
_INSERT_FORBIDDEN_RE = re.compile(r"\bmacro_rules\b|\bmacro_use\b|#[ \t\n]*!")


_PLAIN_MOD_RE = re.compile(r"\Amod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{")
_ATTR_OPEN_RE = re.compile(r"\s*#\s*\[")
_ATTR_NAME_RE = re.compile(r"\s*([A-Za-z_][A-Za-z0-9_]*)")
# Attributes an inserted `#[test] fn` may carry. `ignore` / `should_panic` are
# allowed only because the ordinary findings then count them (`ignore-added` /
# `should-panic-added`), so they still block; anything else (`cfg`, a
# constructor hook, ...) could hide or pre-empt code and is not proven.
_TEST_FN_ATTRS = frozenset({"test", "ignore", "should_panic"})


def _leading_attrs(masked_item: str):
    """`(names, rest_index)` for the outer attributes at the start of a masked
    item (`#[name ...]`), or None when one does not balance."""
    names, k = [], 0
    while True:
        m = _ATTR_OPEN_RE.match(masked_item, k)
        if not m:
            return names, len(masked_item) - len(masked_item[k:].lstrip())
        close = _close(masked_item, m.end() - 1)
        if close is None:
            return None
        n = _ATTR_NAME_RE.match(masked_item, m.end())
        content = re.sub(r"\s+", "", masked_item[m.end():close])
        names.append((n.group(1) if n else "", content))
        k = close + 1


def _one_balanced_item(masked_item: str) -> bool:
    """One balanced item ending at the `}` that closes its own body."""
    if not masked_item.endswith("}"):
        return False
    depth = 0
    for k, c in enumerate(masked_item):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0 or (depth == 0 and c == "}" and k != len(masked_item) - 1):
                return False
    return depth == 0


def _is_safe_inserted_item(masked_item: str, masked_before: str, generated: set) -> bool:
    """True when an inserted top-level item cannot change an existing test.

    Every accepted item is one balanced item with no `macro_rules` /
    `macro_use` / inner attribute in it, and is exactly one of:

    * a plain helper `fn` with NO attribute, whose name occurs nowhere in the
      base -- so it shadows nothing an existing item calls (a local fn silently
      shadows a glob-imported or prelude one);
    * a `#[test] fn` whose attributes are only `test` / `ignore` /
      `should_panic` (the last two are then reported by the ordinary
      findings), whose name occurs nowhere in the base OR is the name of an
      existing generated test (a duplicate is rustc E0428, a loud compile
      failure, never a silent weakening; coordinator pin 2026-11-08);
    * a `#[cfg(test)] mod` (that attribute only) whose name occurs nowhere in
      the base, and every attribute inside which is `test` / `ignore` /
      `should_panic` / `cfg(test)`: it only adds tests.

    `///` doc comments are masked to blanks, so they are not attributes here."""
    if _INSERT_FORBIDDEN_RE.search(masked_item):
        return False
    parsed = _leading_attrs(masked_item)
    if parsed is None:
        return False
    attrs, rest_at = parsed
    rest = masked_item[rest_at:]
    if not _one_balanced_item(rest):
        return False

    def unseen(name: str) -> bool:
        word = r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])"
        return not re.search(word, masked_before)

    names = [n for n, _ in attrs]
    fn = _PLAIN_FN_RE.match(rest)
    if fn and not attrs:
        return unseen(fn.group(1))
    if fn and "test" in names and set(names) <= _TEST_FN_ATTRS:
        return unseen(fn.group(1)) or fn.group(1) in generated
    mod = _PLAIN_MOD_RE.match(rest)
    if mod and [c for _, c in attrs] == ["cfg(test)"]:
        for inner in re.finditer(r"#\s*\[", rest):
            close = _close(rest, inner.end() - 1)
            if close is None:
                return False
            content = re.sub(r"\s+", "", rest[inner.end():close])
            name = _ATTR_NAME_RE.match(content)
            if content != "cfg(test)" and not (name and name.group(1) in _TEST_FN_ATTRS):
                return False
        return unseen(mod.group(1))
    return False


def _explicit_test_name(masked_item):
    """Name of a plain top-level `#[test] fn NAME` item (only test / ignore /
    should_panic attributes, one balanced item), else None."""
    if masked_item is None or _INSERT_FORBIDDEN_RE.search(masked_item):
        return None
    parsed = _leading_attrs(masked_item)
    if parsed is None:
        return None
    attrs, rest_at = parsed
    rest = masked_item[rest_at:]
    if not _one_balanced_item(rest):
        return None
    names = [n for n, _ in attrs]
    fn = _PLAIN_FN_RE.match(rest)
    if fn and "test" in names and set(names) <= _TEST_FN_ATTRS:
        return fn.group(1)
    return None


def _explicit_budget(masked_before_items, masked_after_items) -> dict:
    """`name -> n`: how many MORE plain `#[test] fn name` items the new side
    has than the base (the only thing that may compensate a removed
    invocation; each unit is spent at most once via `_take_budget`). Shared by
    the same-file edit check and the cross-file invocation-count finding."""
    cb, ca = {}, {}
    for items, cnt in ((masked_before_items, cb), (masked_after_items, ca)):
        for m in items:
            n = _explicit_test_name(m)
            if n:
                cnt[n] = cnt.get(n, 0) + 1
    return {n: c - cb.get(n, 0) for n, c in ca.items() if c > cb.get(n, 0)}


def _take_budget(budget: dict, name: str, want: int) -> int:
    got = min(want, budget.get(name, 0))
    if got > 0:
        budget[name] -= got
    return max(got, 0)


def explicit_budget_for_files(before_raw: str, before_masked: str,
                              after_raw: str, after_masked: str):
    """`_explicit_budget` over the top-level items of two whole files, or None
    when either does not balance (then nothing is compensated)."""
    if len(before_masked) != len(before_raw) or len(after_masked) != len(after_raw):
        return None
    ib = _items_in(before_raw, before_masked, 0, len(before_raw))
    ia = _items_in(after_raw, after_masked, 0, len(after_raw))
    if ib is None or ia is None:
        return None
    return _explicit_budget([m for _, m in ib], [m for _, m in ia])


def _own_bodies(masked: str, tpl: str) -> list:
    """Masked `<delim>...<close>` bodies of every `macro_rules! tpl` in
    `masked`; [] when none, or when any does not balance (fail closed: the
    caller then uses every definition)."""
    out = []
    for m in _MACRO_DEF_RE.finditer(masked):
        if m.group(1) != tpl:
            continue
        close = _close(masked, m.end() - 1)
        if close is None:
            return []
        out.append(masked[m.end() - 1:close + 1])
    return out


def compensated_invocation_count(tpl: str, bodies, before_raw: str, before_masked: str,
                                 after_raw: str, after_masked: str, b: int, a: int,
                                 budget) -> int:
    """How many of the `b - a` removed invocations of test-generating macro
    `tpl` are compensated by an added same-named explicit `#[test] fn`
    (spending `budget`, from `explicit_budget_for_files`). 0 -- nothing
    compensated -- whenever anything cannot be read: no budget, a template that
    is not one single plain arm with a parseable name argument (all definitions
    must agree), or an invocation count that differs from the parsed one."""
    if budget is None or not bodies or a >= b:
        return 0
    # A `macro_rules!` is textually scoped: when the edited file defines `tpl`
    # itself (identically on both sides), its invocations here resolve to THAT
    # definition, so only it decides the name argument -- same-named templates
    # of other files (any shape) are irrelevant. Otherwise (no, or a changed,
    # local definition) fall back to every definition, all of which must agree.
    own_b, own_a = _own_bodies(before_masked, tpl), _own_bodies(after_masked, tpl)
    if own_b and own_b == own_a:
        bodies = own_b
    poss = set()
    for body in bodies:
        ok, pos = _single_plain_arm("macro_rules! " + tpl + " " + body, colon=True, multi=True)
        if not ok or pos is None:
            return 0
        poss.add(pos)
    if len(poss) != 1:
        return 0
    pos = poss.pop()
    rx = re.compile(r"(?<![A-Za-z0-9_])" + re.escape(tpl) + r"\s*!\s*[({\[]")

    def names(raw, masked, total):
        found = list(rx.finditer(masked))
        if len(found) != total or len(masked) != len(raw):
            return None
        out = {}
        for m in found:
            key = _invocation_key(raw, masked, m.start(), m.start(), tpl, pos)
            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", key[2]):
                continue  # unparsed name: can never compensate
            out[key[2]] = out.get(key[2], 0) + 1
        return out

    nb = names(before_raw, before_masked, b)
    na = names(after_raw, after_masked, a)
    if nb is None or na is None:
        return 0
    total = 0
    for n, c in nb.items():
        if c > na.get(n, 0):
            total += _take_budget(budget, n, c - na.get(n, 0))
    return min(total, b - a)


def _drop_compensated_removals(eb, ea):
    """`eb` without the invocations `tpl!(NAME ...)` that the new side removed
    but compensated by an ADDED explicit `#[test] fn NAME` of exactly the same
    name (one distinct explicit test per removed invocation, counted per name
    across templates). Any removal not so compensated stays in `eb`, so the
    subsequence / count checks reject it as before. An invocation whose test
    name was not parsed (key text is not a bare identifier) is never
    compensated -- fail closed."""
    ident = r"[A-Za-z_][A-Za-z0-9_]*"
    cnt_b, cnt_a = {}, {}
    for k, _ in eb:
        if k[0] == "inv" and re.fullmatch(ident, k[2]):
            cnt_b[k] = cnt_b.get(k, 0) + 1
    for k, _ in ea:
        if k[0] == "inv" and k in cnt_b:
            cnt_a[k] = cnt_a.get(k, 0) + 1
    removed = {k: c - cnt_a.get(k, 0) for k, c in cnt_b.items()
               if c > cnt_a.get(k, 0)}
    if not removed:
        return eb
    budget = _explicit_budget([m for k, m in eb if k[0] == "other"],
                              [m for k, m in ea if k[0] == "other"])
    drop = {}
    for k, c in removed.items():
        got = _take_budget(budget, k[2], c)
        if got:
            drop[k] = got
    if not drop:
        return eb
    out = []
    for idx in range(len(eb) - 1, -1, -1):
        if drop.get(eb[idx][0], 0) > 0:
            drop[eb[idx][0]] -= 1
            continue
        out.append(eb[idx])
    out.reverse()
    return out


def _mentions_macro(masked_item: str, names) -> bool:
    """True when the masked item invokes (or names) any file-defined macro. An
    item whose text is unavailable (an invocation element carries None) is
    treated as mentioning one: the item edit is refused (fail closed)."""
    if not isinstance(masked_item, str):
        return True
    return any(re.search(r"(?<![A-Za-z0-9_])" + re.escape(n) + r"\s*!", masked_item)
               for n in names)


def template_invocation_edit_is_safe(before: str, after: str, masked_before: str,
                                     masked_after: str, test_attr_re,
                                     item_edit_ok=None) -> bool:
    """True only for the proven-safe shape in the module docstring.

    `item_edit_ok(raw_b, raw_a, masked_b, masked_a)`, when given, may accept a
    changed non-template top-level item (e.g. a helper `impl` whose method body
    gained a line); it must itself reject anything touching macro_rules!,
    invocations or test attributes."""
    if len(masked_before) != len(before) or len(masked_after) != len(after):
        return False
    b = _elements(before, masked_before, test_attr_re)
    a = _elements(after, masked_after, test_attr_re)
    if b is None or a is None:
        return False
    (tb, eb), (ta, ea) = b, a
    if not tb or tb != ta:
        return False
    # The base element sequence must be a SUBSEQUENCE of the new one (keys:
    # template name for an invocation, exact text for anything else), and
    # every element not matched must be an insertable one. Matched greedily:
    # consuming an equal element is never worse than inserting it, so this
    # finds a match whenever one exists, independent of any line diff.
    generated = {k[2] for k, _ in eb if k[0] == "inv"
                 and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", k[2])}
    eb = _drop_compensated_removals(eb, ea)
    macro_names = {m.group(1) for src in (masked_before, masked_after)
                   for m in _MACRO_DEF_RE.finditer(src)}
    i = 0
    for key, masked_item in ea:
        if i < len(eb) and key == eb[i][0]:
            i += 1
            continue
        if (item_edit_ok is not None and i < len(eb) and key[0] == "other"
                and not _mentions_macro(masked_item, macro_names)
                and not _mentions_macro(eb[i][1], macro_names)
                and eb[i][0][0] == "other" and len(eb[i][1]) == len(eb[i][0][1])
                and len(masked_item) == len(key[1])
                and item_edit_ok(eb[i][0][1], key[1], eb[i][1], masked_item)):
            i += 1  # same item with a proven-safe in-body edit
            continue
        if key[0] == "inv":
            continue
        if not _is_safe_inserted_item(masked_item, masked_before, generated):
            return False
    if i != len(eb):
        return False
    for name in tb:
        if sum(1 for k, _ in ea if k[:2] == ("inv", name)) < sum(
                1 for k, _ in eb if k[:2] == ("inv", name)):
            return False
    return True
