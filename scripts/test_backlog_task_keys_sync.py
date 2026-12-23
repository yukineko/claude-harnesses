#!/usr/bin/env python3
"""check-backlog-store.TASK_KEYS must equal the fields of `pub struct Task`
in crates/backlog/src/task.rs (backlog f13ac170). A drift in either direction
is a defect: a missing key rejects valid stores, an extra key lets
`backlog list` fail 'unknown field' after the commit.

DOES NOT PROVE: nested tables (repro / closure) keys; serde renames (none today,
asserted below by the absence of `rename` inside the struct body).
"""
import importlib.util
import re
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
SRC = SCRIPTS.parent / "crates" / "backlog" / "src" / "task.rs"


def struct_fields():
    text = SRC.read_text(encoding="utf-8")
    m = re.search(r"pub struct Task \{\n(.*?)\n\}", text, re.S)
    assert m, "pub struct Task not found"
    body = m.group(1)
    assert "rename" not in body, "serde rename in Task: this test must learn it"
    return set(re.findall(r"^    pub (\w+):", body, re.M))


class TaskKeysSync(unittest.TestCase):
    def test_constant_matches_struct(self):
        spec = importlib.util.spec_from_file_location("cbs", SCRIPTS / "check-backlog-store.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        self.assertEqual(set(mod.TASK_KEYS), struct_fields())


def nested_struct_fields(name):
    text = SRC.read_text(encoding="utf-8")
    m = re.search(
        r"#\[serde\(deny_unknown_fields\)\]\npub struct " + name + r" \{\n(.*?)\n\}", text, re.S)
    assert m, f"pub struct {name} with deny_unknown_fields not found"
    body = m.group(1)
    assert "rename" not in body, f"serde rename in {name}: this test must learn it"
    return set(re.findall(r"^    pub (\w+):", body, re.M))


class NestedKeysSync(unittest.TestCase):
    """NESTED_KEYS (closure / repro) must equal the fields of the Closure / Repro
    structs, each `#[serde(deny_unknown_fields)]` (asserted by the regex)."""

    def test_nested_constants_match_structs(self):
        spec = importlib.util.spec_from_file_location("cbs2", SCRIPTS / "check-backlog-store.py")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        self.assertEqual(set(mod.NESTED_KEYS["closure"]), nested_struct_fields("Closure"))
        self.assertEqual(set(mod.NESTED_KEYS["repro"]), nested_struct_fields("Repro"))
        self.assertEqual(set(mod.NESTED_KEYS["closure.green"]), nested_struct_fields("GreenRun"))
        self.assertEqual(set(mod.NESTED_KEYS["closure.red"]), nested_struct_fields("RedRun"))


class RealUnknownKey(unittest.TestCase):
    """`untestable` is a real Task field (task.rs), so the unknown key here is
    a made-up one; the gate names file, task id and key and exits non-zero, and
    a valid `untestable` row is accepted."""

    def setUp(self):
        spec = importlib.util.spec_from_file_location(
            "schema_t", SCRIPTS / "test_backlog_store_schema_20261223.py")
        self.t = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.t)

    def run_with(self, extra):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            repo = self.t.staged_repo(
                Path(d).resolve(), self.t.task("aaaa0001") + "\n" + self.t.task("bbbb0002", extra))
            return self.t.run_gate(repo)

    def test_made_up_key_rejected_with_names(self):
        r = self.run_with('bogus_key_zz = "x"\n')
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        for needle in (".backlog/tasks.toml", "bbbb0002", "bogus_key_zz"):
            self.assertIn(needle, r.stderr)

    def test_untestable_row_accepted(self):
        r = self.run_with('untestable = "no test can express it"\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
