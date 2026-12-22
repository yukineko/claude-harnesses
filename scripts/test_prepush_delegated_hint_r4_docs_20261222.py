#!/usr/bin/env python3
"""R4 tests for spec prepush-delegated-hint: the `# The push-grant step`
comment paragraph in .githooks/pre-push documents the delegated guidance.

Run: python3 -m pytest -q scripts/test_prepush_delegated_hint_r4_docs_20261222.py

What these tests do NOT prove:
- they check that words appear in the paragraph, not that the prose is true
  of the implementation (the behaviour is R1/R2's job);
- `does not change` / `still blocks` could be satisfied by an unrelated
  sentence in the paragraph; only the paragraph boundary is enforced, not the
  sentence's subject;
- they do not check that the comment and the code were changed in the same
  commit.
"""
import unittest
from pathlib import Path

HOOK = Path(__file__).resolve().parent.parent / ".githooks" / "pre-push"
START = "# The push-grant step"


def paragraph():
    lines = HOOK.read_text(encoding="utf-8").splitlines()
    idx = [i for i, ln in enumerate(lines) if ln.startswith(START)]
    if len(idx) != 1:
        raise AssertionError("expected exactly one %r line, found %d" % (START, len(idx)))
    out = []
    for ln in lines[idx[0]:]:
        s = ln.strip()
        if not s.startswith("#") or s == "#":
            break
        out.append(ln)
    return "\n".join(out)


class R4Docs(unittest.TestCase):
    def test_paragraph_mentions_push_toml_and_delegated(self):
        p = paragraph()
        self.assertIn("push.toml", p, p)
        self.assertIn("--delegated", p, p)

    def test_paragraph_says_verdict_unchanged(self):
        p = paragraph()
        self.assertTrue(
            any(w in p for w in ("does not change", "判定は変えない", "still blocks")),
            "no 'does not change' / '判定は変えない' / 'still blocks' in:\n" + p)


if __name__ == "__main__":
    unittest.main()
