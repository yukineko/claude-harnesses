#!/usr/bin/env python3
"""Review e183 R7-1 (CLAUDE.md section 3, fail-open): check-backlog-store.py
--staged checks only top-level [[task]] keys. An unknown key inside
`[task.closure]` or `[task.repro]` is valid TOML and passes the gate (rc 0),
while backlog 0.3.239 `backlog list` fails on it (Closure and Repro are
`deny_unknown_fields`, crates/backlog/src/task.rs). The gate must reject each.
Control: a schema-valid store with a well-formed [task.repro] passes.

Measured at main f8ff8f0bd: both unknown-key rows rc 0. The claimed
`task = 5` row is NOT reproduced (the gate already rejects it, as an unknown
top-level key), so it is not asserted.

DOES NOT PROVE: other nested tables (green/red runs); wrong types inside
nested tables; that the gate rejects every nested unknown key.
"""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_backlog_store_schema_20261223 import task, staged_repo, run_gate  # noqa: E402

REPRO_FIELDS = 'outcome = "fail"\ncmd = "cargo test -p x"\nobserved_at = 1\ndetail = "d"\n'


class NestedSchema(unittest.TestCase):
    def gate(self, extra_second):
        with tempfile.TemporaryDirectory() as t:
            repo = staged_repo(Path(t).resolve(),
                               task("aaaa0001") + "\n" + task("bbbb0002", extra_second))
            return run_gate(repo)

    def test_control_known_nested_table_passes(self):
        r = self.gate("[task.repro]\n" + REPRO_FIELDS)
        self.assertEqual(r.returncode, 0, f"control rejected: {r.stdout}{r.stderr}")

    def test_unknown_key_in_task_closure_is_rejected(self):
        r = self.gate('[task.closure]\nreason = "x"\nbogus_unknown_key = "x"\n')
        self.assertNotEqual(r.returncode, 0,
                            f"unknown key inside [task.closure] accepted.\n{r.stdout}{r.stderr}")

    def test_unknown_key_in_task_repro_is_rejected(self):
        r = self.gate("[task.repro]\n" + REPRO_FIELDS + 'bogus_unknown_key = "x"\n')
        self.assertNotEqual(r.returncode, 0,
                            f"unknown key inside [task.repro] accepted.\n{r.stdout}{r.stderr}")


if __name__ == "__main__":
    unittest.main()
