//! Stage 2 (docs/DESIGN-fde-stage1-prep.md section 5, PLAN invariant 7): webqa must take over
//! sitecraft's security completion check (secrets in build output, dangerous HTML sinks,
//! `npm audit` high/critical).
//!
//! TEST-AUTHOR ASSUMPTIONS (design doc leaves the interface open):
//!   * Interface: CLI subcommand `webqa check security <project-dir>`.
//!     It scans `<project-dir>/dist` (build output; secrets), `<project-dir>/src/**` and
//!     `<project-dir>/index.html` (sinks) and runs `npm audit --json` in the project dir.
//!   * Exit codes mirror sitecraft `check security`: 0 clean, 1 violation, 2 undetermined.
//!   * Env `WEBQA_NPM` = the npm program (sitecraft has `SITECRAFT_NPM`). `npm audit` needs the
//!     network, so these tests do NOT call the real npm: they point WEBQA_NPM at a stub script
//!     that prints a canned `npm audit --json` document, exactly as sitecraft's own tests do.
//!     That means "npm audit high is detected" is pinned at the parse/decision level only; a run
//!     against the real registry is NOT covered here (not faked, just not tested).
//!   * Secrets are never echoed back (redacted): the output must not contain the secret value.
//!   * A violation names the offending relative path.
//!
//! Every test is `#[ignore = "RED: ..."]`; run with
//! `cargo test -p webqa --test check_security_cli -- --ignored`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// Deterministic pseudo-random string (same generator as sitecraft's check_security.rs).
fn gen(alphabet: &str, n: usize, seed: u64) -> String {
    let chars: Vec<char> = alphabet.chars().collect();
    let mut s = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (0..n)
        .map(|_| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            chars[((s >> 33) as usize) % chars.len()]
        })
        .collect()
}

const UPPER_DIGITS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// Built from pieces so this file itself holds no scannable secret.
fn aws_key() -> String {
    ["AK", "IA"].concat() + &gen(UPPER_DIGITS, 16, 11)
}

fn audit_json(high: u64, critical: u64) -> String {
    let total = high + critical;
    format!(
        r#"{{"auditReportVersion":2,"vulnerabilities":{{}},"metadata":{{"vulnerabilities":{{"info":0,"low":0,"moderate":0,"high":{high},"critical":{critical},"total":{total}}},"dependencies":{{"prod":1,"dev":0,"optional":0,"peer":0,"peerOptional":0,"total":1}}}}}}"#
    )
}

struct Project {
    dir: TempDir,
    tools: TempDir,
}

impl Project {
    /// A project that must be clean.
    fn clean() -> Self {
        let p = Project {
            dir: tempfile::tempdir().unwrap(),
            tools: tempfile::tempdir().unwrap(),
        };
        p.write(
            "package.json",
            r#"{"name":"demo","version":"1.0.0","private":true}"#,
        );
        p.write(
            "package-lock.json",
            r#"{"name":"demo","version":"1.0.0","lockfileVersion":3,"packages":{}}"#,
        );
        p.write(
            "index.html",
            "<!doctype html><html><body><div id=\"app\"></div><script type=\"module\" src=\"/src/main.js\"></script></body></html>\n",
        );
        p.write(
            "src/main.js",
            "document.getElementById('app').textContent = 'hello';\n",
        );
        p.write(
            "dist/index.html",
            "<!doctype html><html><body>hello</body></html>\n",
        );
        p.write("dist/assets/app.js", "document.body.textContent='hello';\n");
        p
    }

    fn write(&self, rel: &str, body: &str) {
        let f = self.dir.path().join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, body).unwrap();
    }

    fn npm_stub(&self, stdout: &str, code: i32) -> PathBuf {
        let payload = self.tools.path().join("audit.json");
        fs::write(&payload, stdout).unwrap();
        let script = self.tools.path().join("npm-stub");
        let body = format!(
            "#!/bin/sh\ncase \" $* \" in *\" audit \"*) ;; *) echo \"npm stub: unexpected args: $*\" >&2; exit 97;; esac\ncat '{}'\nexit {code}\n",
            payload.display()
        );
        fs::write(&script, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        script
    }

    fn run(&self, npm: &Path) -> (Option<i32>, String) {
        let home = tempfile::tempdir().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_webqa"))
            .args(["check", "security"])
            .arg(self.dir.path())
            .env("HOME", home.path())
            .env("WEBQA_NPM", npm)
            .output()
            .expect("spawn webqa");
        (
            out.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn run_clean_audit(&self) -> (Option<i32>, String) {
        let npm = self.npm_stub(&audit_json(0, 0), 0);
        self.run(&npm)
    }
}

/// clap's usage error also exits 2, which would fake "undetermined".
fn assert_subcommand_exists(text: &str) {
    assert!(
        !text.contains("unrecognized subcommand") && !text.contains("Usage:"),
        "`webqa check security` is not implemented: {text}"
    );
}

fn assert_violation(p: &Project, what: &str, must_name: &str, secret: Option<&str>) {
    let (code, text) = p.run_clean_audit();
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(1),
        "{what}: expected violation exit 1; output:\n{text}"
    );
    assert!(
        text.contains(must_name),
        "{what}: output must name {must_name}:\n{text}"
    );
    if let Some(s) = secret {
        assert!(
            !text.contains(s),
            "{what}: secret must be redacted:\n{text}"
        );
    }
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn clean_project_is_clean() {
    let p = Project::clean();
    let (code, text) = p.run_clean_audit();
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(0),
        "clean project must be clean; output:\n{text}"
    );
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn aws_access_key_in_build_is_violation_redacted() {
    let p = Project::clean();
    let key = aws_key();
    p.write("dist/assets/app.js", &format!("const k = \"{key}\";\n"));
    assert_violation(&p, "AWS key in build", "dist/assets/app.js", Some(&key));
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn inner_html_assignment_of_variable_is_violation() {
    let p = Project::clean();
    p.write(
        "src/render.js",
        "export function render(el, html) {\n  el.innerHTML = html;\n}\n",
    );
    assert_violation(&p, "innerHTML sink", "src/render.js", None);
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn eval_is_violation() {
    let p = Project::clean();
    p.write(
        "src/run.js",
        "export function run(code) {\n  return eval(code);\n}\n",
    );
    assert_violation(&p, "eval sink", "src/run.js", None);
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn audit_with_high_is_violation() {
    let p = Project::clean();
    let npm = p.npm_stub(&audit_json(1, 0), 1);
    let (code, text) = p.run(&npm);
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(1),
        "npm audit high must be a violation; output:\n{text}"
    );
    assert!(
        text.to_lowercase().contains("audit"),
        "output must mention audit:\n{text}"
    );
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn audit_with_critical_is_violation() {
    let p = Project::clean();
    let npm = p.npm_stub(&audit_json(0, 1), 1);
    let (code, text) = p.run(&npm);
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(1),
        "npm audit critical must be a violation; output:\n{text}"
    );
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn audit_invalid_json_is_undetermined_not_clean() {
    let p = Project::clean();
    let npm = p.npm_stub("this is not json", 0);
    let (code, text) = p.run(&npm);
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(2),
        "unparseable audit must exit 2; output:\n{text}"
    );
    assert!(
        text.to_lowercase().contains("undetermined"),
        "must say undetermined:\n{text}"
    );
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn missing_npm_executable_is_undetermined_not_clean() {
    let p = Project::clean();
    let (code, text) = p.run(Path::new("/nonexistent/webqa-test-npm"));
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(2),
        "npm that cannot start must exit 2; output:\n{text}"
    );
    assert!(
        text.to_lowercase().contains("undetermined"),
        "must say undetermined:\n{text}"
    );
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn empty_build_dir_is_undetermined_not_clean() {
    let p = Project::clean();
    fs::remove_dir_all(p.dir.path().join("dist")).unwrap();
    fs::create_dir_all(p.dir.path().join("dist")).unwrap();
    let (code, text) = p.run_clean_audit();
    assert_subcommand_exists(&text);
    assert_eq!(
        code,
        Some(2),
        "empty build output must exit 2; output:\n{text}"
    );
}

#[test]
#[ignore = "RED: stage-2 `webqa check security` does not exist yet (sitecraft demotion)"]
fn missing_project_dir_is_undetermined_not_clean() {
    let p = Project::clean();
    let gone = p.dir.path().join("no-such-project");
    let npm = p.npm_stub(&audit_json(0, 0), 0);
    let home = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_webqa"))
        .args(["check", "security"])
        .arg(&gone)
        .env("HOME", home.path())
        .env("WEBQA_NPM", &npm)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_subcommand_exists(&text);
    assert_eq!(
        out.status.code(),
        Some(2),
        "unreadable project must exit 2; output:\n{text}"
    );
}
