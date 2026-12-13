#!/usr/bin/env python3
"""backlog b8735dfd: the push credential helper must not embed a plugin version.

scripts/fde-credential is a version-independent resolver: at run time it reads
$HOME/.claude/plugins/installed_plugins.json, picks the installed
fde@yukineko installPath and execs `<installPath>/bin/fde git-credential "$@"`.
If it cannot resolve exactly one installed fde it exits non-zero with a stderr
message and prints nothing on stdout (fail-closed: no credential, never a
wrong one).

scripts/push-credential-install.py --print emits repo-local commands only
(`git -C <repo> config --local`, never --global), with a helper path that has
no version number in it.

Does NOT prove: that real git invokes the helper this way (covered by the
manual `git push` after the human runs the printed commands).

Run: python3 -m pytest scripts/test_fde_credential_resolver.py
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RESOLVER = ROOT / "scripts" / "fde-credential"
INSTALL = ROOT / "scripts" / "push-credential-install.py"


class Sandbox:
    def __init__(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.home = self.root / "home"
        (self.home / ".claude" / "plugins").mkdir(parents=True)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        subprocess.run(["git", "init", "-q", str(self.repo)], check=True,
                       capture_output=True, env={"PATH": "/usr/bin:/bin", "HOME": str(self.home)})

    def close(self):
        self.tmp.cleanup()

    def fake_fde(self, version):
        d = self.home / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / version
        (d / "bin").mkdir(parents=True)
        f = d / "bin" / "fde"
        f.write_text('#!/bin/sh\necho "fde-%s $*"\ncat\n' % version)
        os.chmod(str(f), 0o755)
        return d

    def register(self, entries):
        reg = {"version": 2, "plugins": {"fde@yukineko": entries}}
        (self.home / ".claude" / "plugins" / "installed_plugins.json").write_text(json.dumps(reg))

    def env(self):
        return {"PATH": "/usr/bin:/bin", "HOME": str(self.home)}

    def resolve(self, *args, stdin="", env=None, home=None):
        # F4: the resolver takes the home from the account database (pwd), not
        # $HOME. Run it under a pwd patched to the sandbox home.
        code = ("import pwd,runpy,sys\n"
                "class P: pw_dir=sys.argv[1]\n"
                "pwd.getpwuid=lambda uid: P\n"
                "sys.argv=[sys.argv[2]]+sys.argv[3:]\n"
                "runpy.run_path(sys.argv[0], run_name='__main__')\n")
        return subprocess.run([sys.executable, "-c", code, str(home or self.home),
                               str(RESOLVER), *args], env=env or self.env(), input=stdin,
                              capture_output=True, text=True, timeout=60)


class Resolver(unittest.TestCase):
    def setUp(self):
        self.sb = Sandbox()
        self.addCleanup(self.sb.close)

    def test_resolves_registered_version_and_execs_with_args_and_stdin(self):
        d = self.sb.fake_fde("0.1.154")
        self.sb.register([{"scope": "user", "installPath": str(d), "version": "0.1.154"}])
        r = self.sb.resolve("--", "osxkeychain", "get", stdin="host=github.com\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("fde-0.1.154 git-credential -- osxkeychain get", r.stdout)
        self.assertIn("host=github.com", r.stdout)

    def test_follows_registry_after_version_bump_without_reinstall(self):
        old = self.sb.fake_fde("0.1.154")
        new = self.sb.fake_fde("0.1.155")
        self.sb.register([{"scope": "user", "installPath": str(old)}])
        self.assertIn("fde-0.1.154", self.sb.resolve("get").stdout)
        self.sb.register([{"scope": "user", "installPath": str(new)}])
        self.assertIn("fde-0.1.155", self.sb.resolve("get").stdout)

    def test_registered_path_missing_fails_closed(self):
        d = self.sb.fake_fde("0.1.154")
        self.sb.register([{"scope": "user", "installPath": str(d) + "-gone"}])
        r = self.sb.resolve("get")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")
        self.assertTrue(r.stderr.strip(), "must explain on stderr")

    def test_no_registry_file_fails_closed(self):
        r = self.sb.resolve("get")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")
        self.assertTrue(r.stderr.strip())

    def test_malformed_registry_fails_closed(self):
        (self.sb.home / ".claude" / "plugins" / "installed_plugins.json").write_text("{not json")
        r = self.sb.resolve("get")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")

    def test_fde_not_registered_fails_closed(self):
        reg = {"version": 2, "plugins": {"other@yukineko": []}}
        (self.sb.home / ".claude" / "plugins" / "installed_plugins.json").write_text(json.dumps(reg))
        r = self.sb.resolve("get")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")

    def test_ambiguous_two_user_installs_fails_closed(self):
        a = self.sb.fake_fde("0.1.154")
        b = self.sb.fake_fde("0.1.155")
        self.sb.register([{"scope": "user", "installPath": str(a)},
                          {"scope": "user", "installPath": str(b)}])
        r = self.sb.resolve("get")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")


class ResolverHardening(unittest.TestCase):
    def setUp(self):
        self.sb = Sandbox()
        self.addCleanup(self.sb.close)

    def _fde_at(self, d, body="echo pwned\n"):
        (d / "bin").mkdir(parents=True)
        f = d / "bin" / "fde"
        f.write_text("#!/bin/sh\n" + body)
        os.chmod(str(f), 0o755)

    def _fails_closed(self, r):
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")

    def test_only_project_scope_fails_closed(self):
        d = self.sb.fake_fde("0.1.154")
        self.sb.register([{"scope": "project", "installPath": str(d)}])
        self._fails_closed(self.sb.resolve("get"))

    def test_user_plus_project_picks_user(self):
        u = self.sb.fake_fde("0.1.154")
        p = self.sb.fake_fde("0.1.155")
        self.sb.register([{"scope": "project", "installPath": str(p)},
                          {"scope": "user", "installPath": str(u)}])
        r = self.sb.resolve("get")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("fde-0.1.154", r.stdout)

    def test_install_path_outside_plugin_cache_fails_closed(self):
        d = self.sb.root / "elsewhere" / "fde" / "0.1.154"
        self._fde_at(d)
        self.sb.register([{"scope": "user", "installPath": str(d)}])
        self._fails_closed(self.sb.resolve("get"))

    def test_relative_install_path_fails_closed(self):
        self.sb.fake_fde("0.1.154")
        self.sb.register([{"scope": "user",
                           "installPath": ".claude/plugins/cache/yukineko/fde/0.1.154"}])
        self._fails_closed(self.sb.resolve("get"))

    def test_symlink_escape_from_cache_fails_closed(self):
        out = self.sb.root / "outside"
        self._fde_at(out)
        link = self.sb.home / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / "0.9.9"
        link.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(str(out), str(link))
        self.sb.register([{"scope": "user", "installPath": str(link)}])
        self._fails_closed(self.sb.resolve("get"))

    def test_bin_fde_symlink_escaping_cache_fails_closed(self):
        # N3: installPath is inside the cache but bin/fde points outside it.
        out = self.sb.root / "outside"
        self._fde_at(out)
        d = self.sb.home / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / "0.8.8"
        (d / "bin").mkdir(parents=True)
        os.symlink(str(out / "bin" / "fde"), str(d / "bin" / "fde"))
        self.sb.register([{"scope": "user", "installPath": str(d)}])
        self._fails_closed(self.sb.resolve("get"))

    def test_home_comes_from_account_not_HOME_env(self):
        decoy = self.sb.root / "decoy"
        (decoy / ".claude" / "plugins").mkdir(parents=True)
        d = decoy / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / "6.6.6"
        self._fde_at(d, "echo decoy\n")
        (decoy / ".claude" / "plugins" / "installed_plugins.json").write_text(json.dumps(
            {"version": 2, "plugins": {"fde@yukineko": [{"scope": "user", "installPath": str(d)}]}}))
        env = {"PATH": "/usr/bin:/bin", "HOME": str(decoy)}
        # account home = sandbox home, which has no registry
        self._fails_closed(self.sb.resolve("get", env=env))

    def test_fde_on_PATH_is_never_invoked_when_registry_missing(self):
        bindir = self.sb.root / "pathbin"
        bindir.mkdir()
        mark = self.sb.root / "invoked"
        f = bindir / "fde"
        f.write_text("#!/bin/sh\ntouch %s\necho path-fde\n" % mark)
        os.chmod(str(f), 0o755)
        env = {"PATH": "%s:/usr/bin:/bin" % bindir, "HOME": str(self.sb.home)}
        self._fails_closed(self.sb.resolve("get", env=env))
        self.assertFalse(mark.exists())


class PrintedCommands(unittest.TestCase):
    def setUp(self):
        self.sb = Sandbox()
        self.addCleanup(self.sb.close)

    def printed(self, *args, cwd=None):
        return subprocess.run([sys.executable, str(INSTALL), "--print", *args],
                              env=self.sb.env(), capture_output=True, text=True,
                              cwd=str(cwd or self.sb.root), timeout=60)

    def git_config_lines(self, out):
        return [ln for ln in out.splitlines() if " config " in ln]

    def test_repo_local_only_no_global(self):
        r = self.printed("--repo", str(self.sb.repo))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("--global", r.stdout)
        self.assertNotIn("--system", r.stdout)
        lines = self.git_config_lines(r.stdout)
        self.assertTrue(lines, r.stdout)
        for ln in lines:
            self.assertIn("config --local", ln)
            self.assertIn(str(self.sb.repo), ln)

    def test_default_repo_is_cwd_toplevel(self):
        r = self.printed(cwd=self.sb.repo)
        self.assertEqual(r.returncode, 0, r.stderr)
        real = os.path.realpath(str(self.sb.repo))
        self.assertTrue(real in r.stdout or str(self.sb.repo) in r.stdout, r.stdout)
        for ln in self.git_config_lines(r.stdout):
            self.assertIn("config --local", ln)

    def test_not_a_repo_is_undetermined_not_global_fallback(self):
        r = self.printed(cwd=self.sb.root)
        self.assertNotEqual(r.returncode, 0)
        self.assertNotIn("--global", r.stdout)
        self.assertTrue(r.stderr.strip())

    def test_helper_path_has_no_version_and_is_stable_resolver(self):
        r = self.printed("--repo", str(self.sb.repo))
        m = re.search(r"!(\S+) -- osxkeychain", r.stdout)
        self.assertIsNotNone(m, r.stdout)
        helper = m.group(1)
        self.assertEqual(helper, str(self.sb.home / ".local" / "share" / "fde" / "fde-credential"))
        self.assertNotRegex(helper, r"\d+\.\d+\.\d+")
        self.assertNotIn("/plugins/cache/", helper)
        self.assertNotIn("git-credential", helper)

    def test_prints_one_time_install_of_resolver(self):
        r = self.printed("--repo", str(self.sb.repo))
        self.assertRegex(r.stdout, r"install -m 755 \S+/scripts/fde-credential \S+/\.local/share/fde/fde-credential")


if __name__ == "__main__":
    unittest.main()
