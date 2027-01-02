#!/usr/bin/env python3
"""backlog RED b753e404: check-test-weakening.py judges a widened verdict
assertion as clean.

`assert_eq!(x, "ask")` rewritten to `assert!(matches!(x, "ask" | "deny"))`
accepts one more outcome than before, yet the gate exits 0. The assertion
count is unchanged, so only the shape of the assertion shows the loss.

Skipped unless BACKLOG_REPRO=1. Does not prove: other widening spellings
(`||`, `contains`), or files that carry a template.
"""

import importlib.util
import os
import unittest
from pathlib import Path

_HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location(
    "ctw_tests", _HERE / "test_check_test_weakening.py"
)
_ctw = importlib.util.module_from_spec(_spec)
exec(  # noqa: S102 -- source-text load, see test_check_fail_open.py (05726f9f)
    compile(_spec.loader.get_source(_spec.name), _spec.origin, "exec", dont_inherit=True),
    _ctw.__dict__,
)

PATH = "crates/demo/tests/verdict.rs"
STRICT = """\
#[test]
fn verdict_is_ask() {
    let x = demo::verdict();
    assert_eq!(x, "ask");
}
"""
WIDENED = STRICT.replace('assert_eq!(x, "ask");', 'assert!(matches!(x, "ask" | "deny"));')


@unittest.skipUnless(os.environ.get("BACKLOG_REPRO") == "1",
                     "backlog RED repro; set BACKLOG_REPRO=1 to run")
class MatchesWideningIsAWeakening(_ctw.GateTestCase):
    def test_widening_assert_eq_to_matches_alternatives_is_blocked(self):
        repo = self.make_repo({PATH: STRICT})
        self.assertClean(*self.run_gate(repo.root))  # control: unchanged tree
        repo.write(PATH, WIDENED)
        repo.commit("test: accept deny as well")
        self.assertBlocks(*self.run_gate(repo.root))


if __name__ == "__main__":
    unittest.main()
