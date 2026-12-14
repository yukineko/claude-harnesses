#!/usr/bin/env python3
"""Tests for scripts/push-credential-install.py (spec env-confine R11).

The script never writes git config: `--print` prints the commands a human runs
with `!`, and `--check [--remote-url URL] [--repo DIR]` computes the effective
credential-helper list the way git's credential.c does and exits 0 only if it is
exactly [our helper] and credential.useHttpPath resolves true for the URL.

Every test uses a temp HOME and temp GIT_CONFIG_GLOBAL / GIT_CONFIG_SYSTEM
files (system file carries `osxkeychain`, global carries `cache`, like the
observed machine). The real ~/.gitconfig and ~/.fde are never read or written,
and `--check` always gets `--repo <temp repo>` so this repo's own config is not
consulted.

Prints `PUSHCRED-INSTALL-OK <count>` only on full success.
"""
import ast
import os
import re
import json
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "push-credential-install.py"
GATED = "https://github.com/yukineko/claude-harnesses.git"
OTHER = "https://github.com/someone/else.git"
FDE_LAUNCHER_NAMES = ["fde-darwin-arm64", "fde-darwin-x86_64",
                      "fde-linux-x86_64", "fde-linux-aarch64"]


def fde_version():
    for ln in (ROOT / "crates" / "fde" / "Cargo.toml").read_text().splitlines():
        m = re.match(r'\s*version\s*=\s*"([^"]+)"', ln)
        if m:
            return m.group(1)
    raise RuntimeError("no version in crates/fde/Cargo.toml")


class Env:
    """A temp HOME with system/global git config files and a temp repo."""

    def __init__(self, global_extra=""):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.home = self.root / "home"
        self.home.mkdir()
        self.system = self.root / "gitconfig-system"
        self.glob = self.root / "gitconfig-global"
        self.system.write_text("[credential]\n\thelper = osxkeychain\n")
        self.glob.write_text("[credential]\n\thelper = cache\n" + global_extra)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.git_env = self.env()
        subprocess.run(["git", "init", "-q", str(self.repo)], env=self.git_env,
                       check=True, capture_output=True)

    def close(self):
        self.tmp.cleanup()

    def env(self, path="/usr/bin:/bin"):
        return {"PATH": path, "HOME": str(self.home),
                "GIT_CONFIG_GLOBAL": str(self.glob),
                "GIT_CONFIG_SYSTEM": str(self.system)}

    def launcher(self, name="fde-cache", with_builds=True, marker=False, under=None):
        """A launcher-shaped `<dir>/bin/fde` (+ per-platform builds)."""
        base = Path(under) if under else self.root / name / "plugins" / "cache" / "x" / "fde" / "9.9.9"
        (base / "bin").mkdir(parents=True, exist_ok=True)
        fde = base / "bin" / "fde"
        fde.write_text('#!/bin/sh\nexec "$(dirname "$0")/fde-$(uname -s)-$(uname -m)" "$@"\n')
        os.chmod(str(fde), 0o755)
        if with_builds:
            for n in FDE_LAUNCHER_NAMES:
                p = base / "bin" / n
                p.write_text("binary FDE_TEST_GRANT_HOME\n" if marker else "binary clean\n")
                os.chmod(str(p), 0o755)
        return fde

    def helper_value(self, fde):
        return "!%s git-credential -- osxkeychain" % fde

    def install_lines(self, fde, url=None, use_http_path="true", reset=True):
        # url=None installs the block for BOTH spellings (.git and .git-less),
        # as `--print` does (backlog a7cc5b7d); an explicit url installs only it.
        urls = [url] if url else [GATED, GATED[: -len(".git")]]
        s = ""
        for u in urls:
            s += '[credential "%s"]\n' % u
            if use_http_path is not None:
                s += "\tuseHttpPath = %s\n" % use_http_path
            if reset:
                s += "\thelper =\n"
            s += "\thelper = %s\n" % self.helper_value(fde)
        return s

    def set_global(self, extra):
        """Name kept for the many callers. b8735dfd review F2: the install now
        lives in the REPO's .git/config (repo-local); global keeps only `cache`."""
        self.glob.write_text("[credential]\n\thelper = cache\n")
        cfg = self.repo / ".git" / "config"
        if not hasattr(self, "_local_base"):
            self._local_base = cfg.read_text()
        cfg.write_text(self._local_base + extra)

    def check(self, *extra, url=None, repo=None, env=None):
        # The resolver's home is the account-database home (pwd), so run the
        # check under a pwd patched to the sandbox home.
        code = ("import pwd,runpy,sys\n"
                "class P: pw_dir=sys.argv[1]\n"
                "pwd.getpwuid=lambda uid: P\n"
                "sys.argv=sys.argv[2:]\n"
                "runpy.run_path(sys.argv[0], run_name='__main__')\n")
        args = [sys.executable, "-c", code, str(self.home), str(SCRIPT), "--check",
                "--repo", str(repo or self.repo)]
        if url:
            args += ["--remote-url", url]
        args += list(extra)
        return subprocess.run(args, env=env or self.env(), capture_output=True, text=True,
                              cwd=str(self.root), timeout=120)

    def printed(self):
        return subprocess.run([sys.executable, str(SCRIPT), "--print", "--repo", str(self.repo)],
                              env=self.env(),
                              capture_output=True, text=True, cwd=str(self.root), timeout=120)


def out_of(r):
    return r.stdout + r.stderr


class Base(unittest.TestCase):
    def setUp(self):
        self.e = Env()

    def tearDown(self):
        self.e.close()


class Presence(unittest.TestCase):
    def test_script_exists(self):
        self.assertTrue(SCRIPT.exists(), "scripts/push-credential-install.py is missing")


class CheckBasics(Base):
    def test_before_install_exit1_names_extra_helpers(self):
        r = self.e.check()
        self.assertEqual(r.returncode, 1, out_of(r))
        self.assertIn("osxkeychain", out_of(r))
        self.assertIn("cache", out_of(r))

    def test_after_applying_printed_commands_exit0(self):
        p = self.e.printed()
        self.assertEqual(p.returncode, 0, out_of(p))
        cmds = [ln for ln in p.stdout.splitlines() if " config --local " in ln]
        self.assertEqual(len(cmds), 6, p.stdout)
        self.assertNotIn("--global", p.stdout)
        m = re.search(r"!(\S+) -- osxkeychain", p.stdout)
        self.assertIsNotNone(m, p.stdout)
        res = Path(m.group(1))
        self.assertTrue(str(res).startswith(str(self.e.home)),
                        "printed resolver path is not under the temp HOME: %s" % res)
        res.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(str(ROOT / "scripts" / "fde-credential"), str(res))
        os.chmod(str(res), 0o755)
        d = self.e.home / ".claude" / "plugins" / "cache" / "yukineko" / "fde" / "1.2.3"
        self.e.launcher(under=d)
        reg = {"version": 2, "plugins": {"fde@yukineko": [
            {"scope": "user", "installPath": str(d)}]}}
        (self.e.home / ".claude" / "plugins" / "installed_plugins.json").write_text(json.dumps(reg))
        for c in cmds:
            argv = shlex.split(c)
            subprocess.run(argv, env=self.e.env(), check=True, capture_output=True,
                           cwd=str(self.e.root))
        r = self.e.check()
        self.assertEqual(r.returncode, 0, out_of(r))

    def test_osxkeychain_added_back_for_url_exit1(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde)
                          + '[credential "%s"]\n\thelper = osxkeychain\n' % GATED)
        r = self.e.check()
        self.assertEqual(r.returncode, 1, out_of(r))

    def test_other_github_repo_unaffected(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde))
        self.assertEqual(self.e.check().returncode, 0)
        r = self.e.check(url=OTHER)
        self.assertEqual(r.returncode, 1, out_of(r))  # its helpers stay osxkeychain+cache
        self.assertIn("osxkeychain", out_of(r))
        self.assertIn("cache", out_of(r))
        self.assertNotIn(str(fde), out_of(r))

    def test_relative_fde_path_exit1(self):
        self.e.set_global('[credential "%s"]\n\tuseHttpPath = true\n\thelper =\n'
                          '\thelper = !bin/fde git-credential -- osxkeychain\n' % GATED)
        self.assertEqual(self.e.check().returncode, 1)


class Ordering(Base):
    def test_helper_without_reset_exit1(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde, reset=False))
        self.assertEqual(self.e.check().returncode, 1)

    def test_reset_before_later_global_cache_exit1(self):
        fde = self.e.launcher()
        self.e.glob.write_text(self.e.install_lines(fde) + "[credential]\n\thelper = cache\n")
        self.assertEqual(self.e.check().returncode, 1)

    def test_later_host_section_helper_exit1(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde)
                          + '[credential "https://github.com"]\n\thelper = !gh auth git-credential\n')
        self.assertEqual(self.e.check().returncode, 1)


class Round6(Base):
    def _installed(self, fde):
        self.e.set_global(self.e.install_lines(fde))

    def test_helper_under_target_debug_exit1(self):
        base = self.e.root / "checkout" / "target" / "debug"
        base.mkdir(parents=True)
        fde = base / "fde"
        fde.write_text("#!/bin/sh\nexit 0\n")
        os.chmod(str(fde), 0o755)
        self._installed(fde)
        self.assertEqual(self.e.check().returncode, 1)

    def test_launcher_next_to_test_grant_dir_build_exit1(self):
        self._installed(self.e.launcher(marker=True))
        self.assertEqual(self.e.check().returncode, 1)

    def test_launcher_without_fde_builds_exit1(self):
        self._installed(self.e.launcher(with_builds=False))
        self.assertEqual(self.e.check().returncode, 1)

    def test_launcher_with_clean_build_accepted(self):
        self._installed(self.e.launcher())
        r = self.e.check()
        self.assertEqual(r.returncode, 0, out_of(r))

    def test_unsupported_url_sections_undetermined_exit1(self):
        fde = self.e.launcher()
        for section in ("https://*.github.com", "https://user@github.com/x.git",
                        "https://github.com/yukineko/claude%2Dharnesses.git",
                        "https://[::1"):
            with self.subTest(section=section):
                self.e.set_global(self.e.install_lines(fde)
                                  + '[credential "%s"]\n\thelper = cache\n' % section)
                self.assertEqual(self.e.check().returncode, 1)

    def test_use_http_path_last_match_wins_false(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde, use_http_path="true")
                          + '[credential "%s"]\n\tuseHttpPath = false\n' % GATED)
        self.assertEqual(self.e.check().returncode, 1)

    def test_use_http_path_last_match_wins_true(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde, use_http_path="false")
                          + '[credential "%s"]\n\tuseHttpPath = true\n' % GATED
                          + '[credential "%s"]\n\tuseHttpPath = true\n' % GATED[: -len(".git")])
        r = self.e.check()
        self.assertEqual(r.returncode, 0, out_of(r))

    def test_use_http_path_unset_exit1(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde, use_http_path=None))
        self.assertEqual(self.e.check().returncode, 1)

    def test_repo_flag_prints_cwd_and_repo_local_reset_changes_verdict(self):
        fde = self.e.launcher()
        self._installed(fde)
        ok = self.e.check()
        self.assertEqual(ok.returncode, 0, out_of(ok))
        self.assertTrue(str(self.e.repo) in out_of(ok) or str(self.e.repo.resolve()) in out_of(ok),
                        "cwd used is not printed: " + out_of(ok))
        other = self.e.root / "repo2"
        other.mkdir()
        subprocess.run(["git", "init", "-q", str(other)], env=self.e.env(), check=True,
                       capture_output=True)
        with open(str(other / ".git" / "config"), "a") as f:
            f.write('[credential "%s"]\n\thelper =\n' % GATED)
        bad = self.e.check(repo=other)
        self.assertEqual(bad.returncode, 1, out_of(bad))
        self.assertTrue(str(other) in out_of(bad) or str(other.resolve()) in out_of(bad))

    def test_print_names_version_independent_resolver_not_cache_or_target(self):
        # b8735dfd: the helper must not embed a plugin version (survives bumps/GC).
        r = self.e.printed()
        self.assertEqual(r.returncode, 0, out_of(r))
        self.assertNotIn("target/", r.stdout)
        m = re.search(r"!(\S+) -- osxkeychain", r.stdout)
        self.assertIsNotNone(m, r.stdout)
        self.assertTrue(m.group(1).endswith("/.local/share/fde/fde-credential"), m.group(1))
        self.assertNotIn(fde_version(), m.group(1))
        self.assertIn("credential.%s.useHttpPath true" % GATED, r.stdout)
        self.assertIn('--add credential.%s.helper ""' % GATED, r.stdout)

    def test_git_config_undeterminable_exit1(self):
        self.e.glob.write_text("[credential\n\thelper = broken\n")
        r = subprocess.run([sys.executable, str(SCRIPT), "--check", "--repo", str(self.e.repo)],
                           env=self.e.env(path=""), capture_output=True, text=True,
                           cwd=str(self.e.root), timeout=120)
        self.assertEqual(r.returncode, 1, out_of(r))


class NoConfigWrite(Base):
    def test_ast_no_subprocess_config_write_outside_printing_helper(self):
        tree = ast.parse(SCRIPT.read_text())
        offenders = []

        class V(ast.NodeVisitor):
            def __init__(self):
                self.stack = []

            def visit_FunctionDef(self, node):
                self.stack.append(node.name)
                self.generic_visit(node)
                self.stack.pop()

            def visit_Call(self, node):
                f = node.func
                is_sub = (isinstance(f, ast.Attribute) and isinstance(f.value, ast.Name)
                          and f.value.id == "subprocess")
                if is_sub and node.args and isinstance(node.args[0], ast.List):
                    lits = [e.value for e in node.args[0].elts
                            if isinstance(e, ast.Constant) and isinstance(e.value, str)]
                    if "config" in lits and any(x in lits for x in ("--global", "--system", "--add")):
                        if not any("print" in n.lower() for n in self.stack):
                            offenders.append(lits)
                self.generic_visit(node)

        V().visit(tree)
        self.assertEqual(offenders, [])

    def test_print_and_check_do_not_modify_config_files(self):
        before = (self.e.glob.read_bytes(), self.e.system.read_bytes())
        self.e.printed()
        self.e.check()
        self.assertEqual((self.e.glob.read_bytes(), self.e.system.read_bytes()), before)


def main():
    suite = unittest.defaultTestLoader.loadTestsFromModule(sys.modules[__name__])
    result = unittest.TextTestRunner(stream=sys.stderr, verbosity=1).run(suite)
    n = result.testsRun
    if result.wasSuccessful() and n >= 1:
        print("PUSHCRED-INSTALL-OK %d" % n)
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
