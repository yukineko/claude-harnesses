#!/usr/bin/env python3
"""Remove the worktree of the branch that was just merged (backlog 20d57764).

User ruling 2026-12-19: 「じゃあ強制する仕組みにして」 -- after 98 merged, clean
worktrees had piled up, worktree cleanup must be a mechanism, not a habit.
Called from .githooks/post-merge (which also runs for fast-forward merges) with
post-merge's own argument (1 = squash merge).

It acts only for a merge made in the PRIMARY worktree (git-dir == common
git-dir); a merge inside a linked worktree (e.g. `git merge main` in a feature
worktree) removes nothing. A squash merge (argv[1] == "1") removes nothing,
because it writes no merge reflog entry. The merged branch is read from the
HEAD reflog subject (`merge <branch>: ...`), and only when that entry's sha is
the current HEAD, so a stale entry from an earlier merge is never acted on.
Other merged-looking worktrees are never swept: a freshly created worktree with
no commits also looks merged and may be in use by an agent.

The worktree and its branch are removed only when ALL hold:
  * the branch tip is an ancestor of HEAD (merged);
  * `git status --porcelain --ignored` lists nothing except regenerable build
    output (target/, __pycache__/, .pytest_cache/, .mypy_cache/, .ruff_cache/,
    *.pyc) -- `git worktree remove` deletes ignored files without --force, so
    an ignored `.env` or log keeps the worktree;
  * the worktree is not locked;
  * for a branch named `session-*`: no live process of this uid has its cwd at
    or below the worktree. <pid>/cwd is scanned under /proc (or the directory
    in REMOVE_MERGED_WORKTREE_PROC_ROOT). Processes of another uid (owner of
    <pid>) are ignored. One exception: a same-uid process whose cwd cannot be
    read AND whose <pid>/cgroup is `.../user@<own uid>.service/init.scope` is
    ignored. Those are the user manager's `systemd --user` and `(sd-pam)`;
    that they have no cwd inside the worktree is an ASSUMPTION, not something
    observed. The worktree is kept when this cannot be determined: no proc
    root, no process visible, or any other same-uid process whose cwd cannot
    be read (including when its cgroup cannot be read). Other branches get no
    process check;
  * the branch is not the primary tree's current branch, and the worktree is
    not the one this runs in.
Removal is `git worktree remove` (never --force) then `git branch -d`.

git runs hooks with GIT_DIR / GIT_INDEX_FILE / GIT_WORK_TREE set; they are
stripped from every git call here so each worktree is read with its own index.

Anything that cannot be determined (git error, unreadable reflog, unknown
location) keeps every worktree and prints why. The script always exits 0
(post-merge cannot block a merge anyway); its one output is a removal or a
printed reason for keeping.
"""
import os
import re
import subprocess
import sys

TAG = "remove-merged-worktree:"
REGENERABLE_DIRS = {"target", "__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache"}
HOOK_ENV = ("GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_PREFIX", "GIT_COMMON_DIR")
ENV = {k: v for k, v in os.environ.items() if k not in HOOK_ENV}


def git(*args, cwd=None):
    r = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, env=ENV)
    return r.returncode, r.stdout.strip(), r.stderr.strip()


def say(msg):
    print(TAG, msg)


def in_primary_worktree():
    rc1, git_dir, e1 = git("rev-parse", "--absolute-git-dir")
    rc2, common, e2 = git("rev-parse", "--git-common-dir")
    if rc1 != 0 or rc2 != 0 or not git_dir or not common:
        say("kept all: cannot determine the current worktree (%s)" % (e1 or e2 or "empty"))
        return False
    common = os.path.realpath(common if os.path.isabs(common) else os.path.join(os.getcwd(), common))
    return os.path.realpath(git_dir) == common


def merged_branch():
    rc, line, err = git("reflog", "-1", "--format=%H %gs", "HEAD")
    rc2, head, err2 = git("rev-parse", "HEAD")
    if rc != 0 or rc2 != 0 or not line or not head:
        say("kept all: cannot read the HEAD reflog (%s)" % (err or err2 or "empty"))
        return None
    sha, _, subject = line.partition(" ")
    if sha != head:
        return None  # the latest reflog entry is not this HEAD: nothing was just merged
    m = re.match(r"^merge (\S+): ", subject)
    return m.group(1) if m else None


def worktrees():
    rc, out, err = git("worktree", "list", "--porcelain")
    if rc != 0:
        say("kept all: git worktree list failed (%s)" % err)
        return None
    items, cur = [], {}
    for line in out.splitlines() + [""]:
        if not line:
            if cur:
                items.append(cur)
            cur = {}
            continue
        key, _, val = line.partition(" ")
        cur[key] = val if val else True
    return items


def regenerable(path):
    path = path.strip().strip('"')
    if path.endswith(".pyc"):
        return True
    return any(part in REGENERABLE_DIRS for part in path.rstrip("/").split("/"))


def keep_reason(path):
    """None when the worktree may be removed, else why it is kept."""
    rc, status, err = git("status", "--porcelain", "--ignored", cwd=path)
    if rc != 0:
        return "git status failed (%s)" % err
    for line in status.splitlines():
        code, name = line[:2], line[3:]
        if code != "!!":
            return "it has uncommitted or untracked files"
        if not regenerable(name):
            return "it has an ignored file that is not build output (%s)" % name.strip()
    return None


def in_user_manager_scope(proc, uid):
    """True only when <proc>/cgroup names this uid's user manager init.scope."""
    try:
        with open(os.path.join(proc, "cgroup"), encoding="utf-8") as f:
            lines = f.read().splitlines()
    except (OSError, UnicodeError):
        return False
    suffix = "/user@%d.service/init.scope" % uid
    for line in lines:
        fields = line.split(":", 2)
        # only systemd's own hierarchy: cgroup v2, or v1 name=systemd
        if len(fields) == 3 and fields[1] in ("", "name=systemd") and fields[2].endswith(suffix):
            return True
    return False


def process_reason(path):
    """None when no live same-uid process sits in the worktree, else why keep."""
    root = os.environ.get("REMOVE_MERGED_WORKTREE_PROC_ROOT") or "/proc"
    try:
        pids = [name for name in os.listdir(root) if name.isdigit()]
    except OSError as e:
        return "cannot determine process cwds (%s)" % e
    if not pids:
        return "cannot determine process cwds (no process visible in %s)" % root
    target = os.path.realpath(path)
    uid = os.getuid()
    for pid in pids:
        proc = os.path.join(root, pid)
        try:
            if os.stat(proc).st_uid != uid:
                continue
        except OSError as e:
            if not os.path.lexists(proc):
                continue  # the process exited during the scan
            return "cannot determine the owner of process %s (%s)" % (pid, e.strerror)
        try:
            cwd = os.readlink(os.path.join(proc, "cwd"))
        except OSError as e:
            if not os.path.lexists(proc):
                continue  # the process exited during the scan
            if in_user_manager_scope(proc, uid):
                continue  # assumed not to sit in a worktree (see the docstring)
            return "cannot determine the cwd of process %s (%s)" % (pid, e.strerror)
        cwd = os.path.realpath(cwd)
        if cwd == target or cwd.startswith(target + os.sep):
            return "process %s has its cwd inside it (%s)" % (pid, cwd)
    return None


def main(argv):
    if len(argv) > 1 and argv[1] == "1":
        return  # squash merge: no merge reflog entry, nothing was merged as a branch
    if not in_primary_worktree():
        return  # merges inside linked worktrees never remove anything
    branch = merged_branch()
    if not branch:
        return
    rc, current, err = git("symbolic-ref", "-q", "--short", "HEAD")
    if rc == 0 and current == branch:
        say("kept %s: it is the primary tree's current branch" % branch)
        return
    items = worktrees()
    if items is None:
        return
    ref = "refs/heads/" + branch
    match = [w for w in items if w.get("branch") == ref]
    if not match:
        return  # the merged branch has no worktree
    wt = match[0]
    path = wt["worktree"]
    rc, here, err = git("rev-parse", "--show-toplevel")
    if rc != 0 or not here:
        say("kept %s: cannot determine the current worktree (%s)" % (path, err or "empty"))
        return
    if os.path.realpath(here) == os.path.realpath(path):
        say("kept %s: it is the current worktree" % path)
        return
    if wt.get("locked"):
        say("kept %s: locked" % path)
        return
    if git("merge-base", "--is-ancestor", ref, "HEAD")[0] != 0:
        say("kept %s: %s is not merged into HEAD (or cannot be determined)" % (path, branch))
        return
    why = keep_reason(path)
    if not why and branch.startswith("session-"):
        why = process_reason(path)
    if why:
        say("kept %s: %s" % (path, why))
        return
    rc, _, err = git("worktree", "remove", path)
    if rc != 0:
        say("kept %s: git worktree remove refused (%s)" % (path, err))
        return
    rc, _, err = git("branch", "-d", branch)
    if rc != 0:
        say("removed worktree %s; kept branch %s (%s)" % (path, branch, err))
        return
    say("removed worktree %s and branch %s" % (path, branch))


if __name__ == "__main__":
    try:
        main(sys.argv)
    except Exception as e:  # never break the merge; say what happened
        say("kept all: unexpected error %r" % (e,))
    sys.exit(0)
