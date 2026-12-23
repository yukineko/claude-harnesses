#!/usr/bin/env python3
"""Review 7d65 R9X-3 (CLAUDE.md section 3, fail-open): check-backlog-store.py
NESTED_KEYS covers [task.closure] and [task.repro] but not the tables nested one
level deeper, [task.closure.green] (GreenRun) and [task.closure.red] (RedRun).
Both structs are `#[serde(deny_unknown_fields)]` (crates/backlog/src/task.rs),
so an unknown key inside either is valid TOML that passes the gate (rc 0) while
0.3.239 `backlog list` fails on the row. The gate must reject each.
Control: a done row with well-formed closure.green and closure.red passes.

DOES NOT PROVE: wrong value types inside green/red; missing required fields;
that the gate rejects every nested unknown key at any depth.
"""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_backlog_store_schema_20261223 import task, staged_repo, run_gate  # noqa: E402

CLOSURE = '[task.closure]\nreason = "fixed"\n'
GREEN_FIELDS = ('runner = "cargo"\ncmd = "cargo test -p x"\nexit = 0\npassed = 3\n'
                'rev = "abc123"\nobserved_at = 1\noutput_digest = "d"\nexcerpt = "ok"\n')
RED_FIELDS = ('rev = "abc122"\nkind = "not-executed"\nexecuted = false\nnote = "ruling"\n')


def done_row(tid, extra):
    return task(tid, extra).replace('status = "pending"', 'status = "done"', 1)


class ClosureRuns(unittest.TestCase):
    def gate(self, extra):
        with tempfile.TemporaryDirectory() as t:
            repo = staged_repo(Path(t).resolve(),
                               task("aaaa0001") + "\n" + done_row("bbbb0002", extra))
            return run_gate(repo)

    def test_control_well_formed_green_and_red_pass(self):
        r = self.gate(CLOSURE + "[task.closure.green]\n" + GREEN_FIELDS
                      + "[task.closure.red]\n" + RED_FIELDS)
        self.assertEqual(r.returncode, 0, f"control rejected: {r.stdout}{r.stderr}")

    def test_unknown_key_in_closure_green_is_rejected(self):
        r = self.gate(CLOSURE + "[task.closure.green]\n" + GREEN_FIELDS
                      + 'bogus_unknown_key = "x"\n')
        self.assertNotEqual(r.returncode, 0,
                            f"unknown key inside [task.closure.green] accepted.\n{r.stdout}{r.stderr}")

    def test_unknown_key_in_closure_red_is_rejected(self):
        r = self.gate(CLOSURE + "[task.closure.red]\n" + RED_FIELDS
                      + 'bogus_unknown_key = "x"\n')
        self.assertNotEqual(r.returncode, 0,
                            f"unknown key inside [task.closure.red] accepted.\n{r.stdout}{r.stderr}")


if __name__ == "__main__":
    unittest.main()
