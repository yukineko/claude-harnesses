"""RED repro: fde gate denies a read-only command-substitution assignment.

Observed 2026-12-23: `t=$(echo x); echo $t` writes nothing and has no
redirect, yet `fde gate` denies it as "a redirect target or an argument of a
write-capable command" under the fde state-dir protection, even with no
registered target. An assignment is not a write position.
"""
import json
import shutil
import subprocess

import pytest

PAYLOAD = {
    "hook_event_name": "PreToolUse",
    "session_id": "repro-assign-subst",
    "tool_name": "Bash",
    "tool_input": {"command": "t=$(echo x); echo $t"},
    "cwd": "/tmp",
}


def test_readonly_command_substitution_assignment_is_allowed():
    if shutil.which("fde") is None:
        pytest.fail("fde not on PATH: cannot observe the gate (undetermined)")
    r = subprocess.run(
        ["fde", "gate"], input=json.dumps(PAYLOAD), text=True, capture_output=True
    )
    assert r.returncode == 0, f"fde gate denied (exit {r.returncode}): {r.stderr.strip()}"
