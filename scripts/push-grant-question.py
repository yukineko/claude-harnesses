#!/usr/bin/env python3
"""Print the AskUserQuestion text for a push grant (spec env-confine R7).

    push-grant-question.py <remote-name> <remote-url> <remote-ref> <sha>

Run inside the git repo being pushed. Prints the `[push-grant <url> <ref>
<sha>]` marker, the `git log --oneline` of the unpushed range
(`refs/remotes/<remote>/<branch>..<sha>`) and a `git diff --stat` of it. For
an all-zero sha (a deletion) it prints the ref being deleted and the remote's
last known sha instead.

Exit 1 with EMPTY stdout when the range cannot be determined (no
remote-tracking ref, git failing): a question without the commits is not an
informed approval, so nothing pasteable is produced. The issuer cannot verify
that the model pastes this text unchanged (documented limit, spec A14).
"""
import subprocess
import sys

ZERO = "0" * 40


def git(*args):
    r = subprocess.run(["git"] + list(args), capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (" ".join(args), r.stderr.strip()))
    return r.stdout


def tracking_ref(remote, remote_ref):
    if remote_ref.startswith("refs/heads/"):
        return "refs/remotes/%s/%s" % (remote, remote_ref[len("refs/heads/"):])
    raise RuntimeError("no remote-tracking ref for %s" % remote_ref)


def build(remote, url, remote_ref, sha):
    if remote_ref != "refs/heads/main":
        raise RuntimeError("only refs/heads/main takes a push grant, not %s" % remote_ref)
    marker = "[push-grant %s %s %s]" % (url, remote_ref, sha)
    if sha == ZERO:
        last = git("rev-parse", "--verify", "--quiet",
                   tracking_ref(remote, remote_ref) + "^{commit}").strip()
        if not last:
            raise RuntimeError("remote last known sha unavailable")
        return ("Delete %s on %s? Last known remote sha: %s\n%s\n"
                % (remote_ref, url, last, marker))
    track = tracking_ref(remote, remote_ref)
    base = git("rev-parse", "--verify", track + "^{commit}").strip()
    rng = "%s..%s" % (base, sha)
    log = git("log", "--oneline", rng)
    stat = git("diff", "--stat", base, sha)
    return ("Push %s to %s (%s)?\n\nCommits:\n%s\nDiffstat:\n%s\n%s\n"
            % (remote_ref, remote, url, log, stat, marker))


def main(argv):
    if len(argv) != 4:
        sys.stderr.write("usage: push-grant-question.py <remote-name> <remote-url> <remote-ref> <sha>\n")
        return 1
    try:
        text = build(*argv)
    except Exception as e:
        sys.stderr.write("push-grant-question: cannot build question: %s\n" % e)
        return 1
    sys.stdout.write(text)
    sys.stdout.write("\nInstructions: ask with AskUserQuestion, paste the text above verbatim "
                     "(including the [push-grant ...] marker), and make the approve option's "
                     "label exactly: push を許可する (any other label, including 批准する, "
                     "records no grant).\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
