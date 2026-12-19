#!/usr/bin/env python3
"""Remove the worktree of the branch that was just merged (backlog 20d57764).

User ruling 2026-12-19: 「じゃあ強制する仕組みにして」 -- after 98 merged, clean
worktrees had piled up, worktree cleanup must be a mechanism, not a habit.
Called from .githooks/post-merge (which also runs for fast-forward merges).

Only the branch JUST merged is touched: the merged branch name is read from the
HEAD reflog subject (`merge <branch>: ...`). Other merged-looking worktrees are
never swept, because a freshly created worktree with no commits also looks
merged and may be in use by an agent.

The worktree and its branch are removed only when ALL hold:
  * the branch tip is an ancestor of HEAD (merged);
  * the worktree is clean (`git status --porcelain` empty);
  * the worktree is not locked;
  * the branch name does not start with `session-` (session worktrees are
    merged into main repeatedly and must stay);
  * the worktree is not the one this runs in.
Removal is `git worktree remove` (never --force) then `git branch -d`, so git
itself refuses anything unmerged or dirty a second time.

Anything that cannot be determined (unreadable reflog, git error) keeps the
worktree and prints why. This script never makes the merge fail: it always
exits 0 (post-merge cannot block a merge anyway). It decides nothing about the
merge; its one output is a removal or a printed reason for keeping.
"""
import os
import re
import subprocess
import sys

TAG = "remove-merged-worktree:"


def git(*args, cwd=None):
    r = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    return r.returncode, r.stdout.strip(), r.stderr.strip()


def say(msg):
    print(TAG, msg)


def merged_branch():
    rc, subject, err = git("reflog", "-1", "--format=%gs", "HEAD")
    if rc != 0 or not subject:
        say("kept: cannot read the HEAD reflog (%s)" % (err or "empty"))
        return None
    m = re.match(r"^merge (\S+): ", subject)
    if not m:
        return None  # not a merge entry (e.g. a pull with another subject): nothing to do
    return m.group(1)


def worktrees():
    rc, out, err = git("worktree", "list", "--porcelain")
    if rc != 0:
        say("kept: git worktree list failed (%s)" % err)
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


def main():
    branch = merged_branch()
    if not branch:
        return
    if branch.startswith("session-"):
        say("kept %s: session worktrees are merged repeatedly" % branch)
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
    rc, here, _ = git("rev-parse", "--show-toplevel")
    if rc == 0 and os.path.realpath(here) == os.path.realpath(path):
        say("kept %s: it is the current worktree" % path)
        return
    if wt.get("locked"):
        say("kept %s: locked" % path)
        return
    if git("merge-base", "--is-ancestor", ref, "HEAD")[0] != 0:
        say("kept %s: %s is not merged into HEAD (or cannot be determined)" % (path, branch))
        return
    rc, status, err = git("status", "--porcelain", cwd=path)
    if rc != 0:
        say("kept %s: git status failed (%s)" % (path, err))
        return
    if status:
        say("kept %s: it has uncommitted or untracked files" % path)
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
        main()
    except Exception as e:  # never break the merge; say what happened
        say("kept: unexpected error %r" % (e,))
    sys.exit(0)
