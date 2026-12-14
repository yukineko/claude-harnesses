#!/usr/bin/env python3
"""b8735dfd review F1/F2: `push-credential-install.py --check` for the resolver
form must perform the resolver's own resolution and judge the resolved binary,
compare the installed resolver with scripts/fde-credential, and accept helpers
only from the repo-local config.

Run: python3 -m pytest scripts/test_fde_credential_check.py
"""
import json
import os
import shutil
import unittest

from test_push_credential_install import Env, GATED, ROOT, out_of

SRC = ROOT / "scripts" / "fde-credential"


class ResolverCheck(unittest.TestCase):
    def setUp(self):
        self.e = Env()
        self.addCleanup(self.e.close)
        self.res = self.e.home / ".local" / "share" / "fde" / "fde-credential"
        self.res.parent.mkdir(parents=True)
        shutil.copy(str(SRC), str(self.res))
        os.chmod(str(self.res), 0o755)

    def cache_dir(self, ver="1.2.3"):
        return self.e.home / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / ver

    def register(self, install_path):
        reg = {"version": 2, "plugins": {"fde@yukineko": [
            {"scope": "user", "installPath": str(install_path)}]}}
        p = self.e.home / ".claude" / "plugins" / "installed_plugins.json"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(reg))

    def config_lines(self):
        # both URL spellings, as `push-credential-install.py --print` installs
        # (backlog a7cc5b7d)
        return ''.join('[credential "%s"]\n\tuseHttpPath = true\n\thelper =\n'
                       '\thelper = !%s -- osxkeychain\n' % (u, self.res)
                       for u in (GATED, GATED[: -len(".git")]))

    def install_local(self):
        self.e.set_global(self.config_lines())

    def good(self):
        d = self.cache_dir()
        self.e.launcher(under=d)
        self.register(d)
        self.install_local()

    def test_good_install_is_ok(self):
        self.good()
        r = self.e.check()
        self.assertEqual(r.returncode, 0, out_of(r))

    def test_registry_missing_fails(self):
        self.e.launcher(under=self.cache_dir())
        self.install_local()
        r = self.e.check()
        self.assertNotEqual(r.returncode, 0, out_of(r))

    def test_resolved_fde_is_test_grant_build_fails(self):
        d = self.cache_dir()
        self.e.launcher(under=d, marker=True)
        self.register(d)
        self.install_local()
        r = self.e.check()
        self.assertNotEqual(r.returncode, 0, out_of(r))

    def test_resolved_fde_without_builds_fails(self):
        d = self.cache_dir()
        self.e.launcher(under=d, with_builds=False)
        self.register(d)
        self.install_local()
        self.assertNotEqual(self.e.check().returncode, 0)

    def test_installed_resolver_content_differs_fails(self):
        self.good()
        # N2: a substitute that is still a valid, resolving resolver, so only
        # the byte comparison can reject it.
        self.res.write_text(SRC.read_text() + "\n# tampered\n")
        os.chmod(str(self.res), 0o755)
        r = self.e.check()
        self.assertNotEqual(r.returncode, 0, out_of(r))

    def test_helper_set_via_global_only_fails(self):
        d = self.cache_dir()
        self.e.launcher(under=d)
        self.register(d)
        self.e.glob.write_text("[credential]\n\thelper = cache\n" + self.config_lines())
        r = self.e.check()
        self.assertNotEqual(r.returncode, 0, out_of(r))

    def test_HOME_differs_from_account_home_fails(self):
        # N1: git runs the resolver with the account home; a check that
        # resolved via $HOME would judge a binary git never execs.
        self.good()
        other = self.e.root / "otherhome"
        d = other / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / "1.2.3"
        self.e.launcher(under=d)  # a fully valid install under $HOME too
        reg = {"version": 2, "plugins": {"fde@yukineko": [
            {"scope": "user", "installPath": str(d)}]}}
        (other / ".claude" / "plugins" / "installed_plugins.json").write_text(json.dumps(reg))
        env = self.e.env()
        env["HOME"] = str(other)
        r = self.e.check(env=env)
        self.assertNotEqual(r.returncode, 0, out_of(r))

    def test_global_helper_reset_by_local_install_stays_ok(self):
        # global is read before local; the local `helper =` resets it, so the
        # effective list is exactly our local helper.
        self.good()
        self.e.glob.write_text('[credential "%s"]\n\thelper = !gh auth git-credential\n' % GATED)
        self.assertEqual(self.e.check().returncode, 0)


if __name__ == "__main__":
    unittest.main()
