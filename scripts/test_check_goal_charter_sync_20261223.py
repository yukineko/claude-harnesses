"""want 23f5cf38: scripts/check-goal-charter-sync.py (pre-commit).

Contract pinned here: run with cwd = the repository being committed, no
arguments. Only when `.compass/goal.toml` or `.compass/charter.md` is staged it
performs `compass goal check` on what is about to be committed: mismatch => 1,
cannot determine => 2, otherwise 0. compass is taken from the workspace the
script lives in (the temp repos here have no Cargo.toml), so these tests are
end-to-end and build the real binary.
"""

import os
import subprocess
import sys
from pathlib import Path

import pytest

pytestmark = pytest.mark.xfail(strict=True, reason="RED(23f5cf38)")

REPO = Path(__file__).resolve().parent.parent
SCRIPT = REPO / "scripts" / "check-goal-charter-sync.py"
GOAL = 'north_star = "N"\n\n[[dod]]\nid = "DoD-C1"\ntext = ": first"\n'
GOAL2 = 'north_star = "N2"\n\n[[dod]]\nid = "DoD-C1"\ntext = ": first"\n'


def _env():
    return {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}


def git(root, *args):
    subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
         "-c", "core.hooksPath=/dev/null", *args],
        cwd=root, env=_env(), check=True, capture_output=True,
    )


def put(root, rel, text):
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def rendered(root):
    out = subprocess.run(
        ["cargo", "run", "--quiet", "--manifest-path", str(REPO / "Cargo.toml"),
         "-p", "compass", "--", "goal", "render", "--root", str(root)],
        cwd=REPO, env=_env(), capture_output=True, timeout=900,
    )
    assert out.returncode == 0, out.stderr.decode(errors="replace")
    return out.stdout.decode("utf-8")


def check(cwd):
    # python itself exits 2 for a missing script, which would satisfy the
    # "cannot determine" cases vacuously.
    assert SCRIPT.is_file(), f"{SCRIPT} does not exist"
    return subprocess.run(
        [sys.executable, str(SCRIPT)], cwd=cwd, env=_env(),
        capture_output=True, text=True, timeout=900,
    )


def init(tmp_path):
    root = tmp_path / "repo"
    root.mkdir()
    git(root, "init", "-q", "-b", "main")
    put(root, "README", "x\n")
    git(root, "add", "README")
    git(root, "commit", "-q", "-m", "init")
    return root


def commit_all(root):
    git(root, "add", "-A")
    git(root, "commit", "-q", "-m", "more")


def test_staged_pair_in_sync_passes(tmp_path):
    root = init(tmp_path)
    put(root, ".compass/goal.toml", GOAL)
    put(root, ".compass/charter.md", rendered(root))
    git(root, "add", ".compass")
    r = check(root)
    assert r.returncode == 0, r.stderr


@pytest.mark.parametrize("edited", ["goal", "charter"])
def test_staged_drift_is_blocked(tmp_path, edited):
    root = init(tmp_path)
    put(root, ".compass/goal.toml", GOAL)
    good = rendered(root)
    put(root, ".compass/charter.md", good)
    commit_all(root)
    if edited == "goal":
        put(root, ".compass/goal.toml", GOAL2)
        git(root, "add", ".compass/goal.toml")
    else:
        put(root, ".compass/charter.md", good + "hand edit\n")
        git(root, "add", ".compass/charter.md")
    r = check(root)
    assert r.returncode == 1, r.stderr
    assert "charter" in r.stderr


def test_staged_charter_deletion_is_blocked(tmp_path):
    root = init(tmp_path)
    put(root, ".compass/goal.toml", GOAL)
    put(root, ".compass/charter.md", rendered(root))
    commit_all(root)
    git(root, "rm", "-q", ".compass/charter.md")
    r = check(root)
    assert r.returncode == 1, r.stderr


def test_the_index_is_judged_not_the_working_tree(tmp_path):
    """goal.toml staged, the regenerated charter.md left unstaged: the commit
    would be out of sync even though the working tree is not."""
    root = init(tmp_path)
    put(root, ".compass/goal.toml", GOAL)
    put(root, ".compass/charter.md", rendered(root))
    commit_all(root)
    put(root, ".compass/goal.toml", GOAL2)
    git(root, "add", ".compass/goal.toml")
    put(root, ".compass/charter.md", rendered(root))
    r = check(root)
    assert r.returncode == 1, r.stderr


def test_drift_without_staged_goal_files_is_not_checked(tmp_path):
    root = init(tmp_path)
    put(root, ".compass/goal.toml", GOAL)
    put(root, ".compass/charter.md", "drifted\n")
    commit_all(root)
    put(root, "README", "y\n")
    git(root, "add", "README")
    r = check(root)
    assert r.returncode == 0, r.stderr


def test_repo_without_goal_toml_passes(tmp_path):
    root = init(tmp_path)
    put(root, ".compass/charter.md", "hand written\n")
    git(root, "add", ".compass")
    r = check(root)
    assert r.returncode == 0, r.stderr


def test_staged_broken_goal_is_undetermined(tmp_path):
    root = init(tmp_path)
    put(root, ".compass/goal.toml", "north_star = \n")
    put(root, ".compass/charter.md", "x\n")
    git(root, "add", ".compass")
    r = check(root)
    assert r.returncode == 2, r.stderr
    assert "goal" in r.stderr


def test_outside_a_git_repository_is_undetermined(tmp_path):
    r = check(tmp_path)
    assert r.returncode == 2, r.stderr
    assert "goal" in r.stderr


def test_pre_commit_runs_the_script():
    lines = (REPO / ".githooks" / "pre-commit").read_text(encoding="utf-8").splitlines()
    assert any(
        line.split()[:2] == ["run", "check-goal-charter-sync.py"] for line in lines
    ), "check-goal-charter-sync.py is not wired into .githooks/pre-commit"
