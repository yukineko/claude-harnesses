#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 波 2 B4（本番破壊）: profile 層で `prod_destructive` が有効なとき、blastguard は Bash の
//! 本番変更系（kubectl/helm/terraform/aws/gcloud/psql/mysql/mongosh）を deny する。
//!
//! 層: baseline `<HOME>/.config/harness/profile/baseline.toml`、user `.../user.toml`、
//! repo `scoped_dir(<HOME>/.config/harness/profile/repos, scope)/profile.toml`。
//! どの層でも有効なら有効。壊れた層は Undetermined: カテゴリに当たるコマンドだけ deny。
//! 各 deny 系には同 fixture の allow 対照（読み取り系）を置く。
//!
//! 証明しないこと: 列挙外の CLI/サブコマンド、シェル構文の網羅（サブシェル・変数展開・
//! `xargs`・`bash -c`）、deny 理由文の文言、Ask 判定、repo 層の symlink/worktree 経由の解決、
//! 無効時の各コマンドの具体的な既存判定（「deny でない」ことだけ）。

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ENABLED: &str = "deny = [\"prod_destructive\"]\n";

struct Fx {
    tmp: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let fx = Fx {
            tmp: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::create_dir_all(fx.tmp.path().join("tmpdir")).unwrap();
        fx
    }
    fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }
    fn profile_dir(&self) -> PathBuf {
        self.home().join(".config/harness/profile")
    }
    fn write_layer(&self, name: &str, body: &str) {
        let d = self.profile_dir();
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name), body).unwrap();
    }
    /// git repo を作って cwd を返す（repo 層の scope 解決に必要）。
    fn repo(&self, name: &str) -> PathBuf {
        let p = self.tmp.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        let st = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&p)
            .status()
            .unwrap();
        assert!(st.success(), "git init failed");
        p
    }
    fn write_repo_layer(&self, cwd: &Path, body: &str) {
        let scope = match harness_core::scope::resolve(cwd) {
            harness_core::verdict::Determination::Known(s) => s,
            _ => panic!("scope unresolved in test"),
        };
        let d = harness_core::scope::scoped_dir(&self.profile_dir().join("repos"), &scope);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("profile.toml"), body).unwrap();
    }
    /// (deny したか, deny の usage rule, stdout) を返す。
    fn run_in(&self, cwd: &Path, command: &str) -> (bool, String, String) {
        let usage = self.tmp.path().join("usage");
        let _ = std::fs::remove_dir_all(&usage);
        let p = serde_json::json!({
            "session_id": "b4-prod-destructive",
            "cwd": cwd,
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": command},
        });
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.env_clear()
            .env("HOME", self.home())
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", self.tmp.path().join("tmpdir"))
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDE_PROJECT_DIR", cwd)
            .env("BLASTGUARD_APPROVALS_DIR", self.tmp.path().join("store"))
            .env("HARNESS_USAGE_DIR", &usage)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
        assert!(out.status.success(), "hook exited {:?}", out.status);
        let stdout = String::from_utf8_lossy(&out.stdout).to_string();
        let denied = serde_json::from_str::<serde_json::Value>(stdout.trim())
            .map(|v| v["hookSpecificOutput"]["permissionDecision"] == "deny")
            .unwrap_or(false);
        let mut rule = String::new();
        if let Ok(rd) = std::fs::read_dir(&usage) {
            for e in rd.flatten() {
                if let Ok(t) = std::fs::read_to_string(e.path()) {
                    for l in t.lines() {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
                            if v["name"] == "blastguard" && v["outcome"] == "deny" {
                                rule = v["rule"].as_str().unwrap_or("").to_string();
                            }
                        }
                    }
                }
            }
        }
        (denied, rule, stdout)
    }
    fn run(&self, command: &str) -> (bool, String, String) {
        let cwd = self.tmp.path().join("proj");
        std::fs::create_dir_all(&cwd).unwrap();
        self.run_in(&cwd, command)
    }
}

fn enabled() -> Fx {
    let fx = Fx::new();
    fx.write_layer("baseline.toml", ENABLED);
    fx
}

fn assert_denied(fx: &Fx, cmds: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        let (denied, rule, out) = fx.run(c);
        if !denied || rule.is_empty() || rule == "unknown" {
            bad.push(format!("{c:?}: denied={denied} rule={rule:?} stdout={out}"));
        }
    }
    assert!(
        bad.is_empty(),
        "deny されるべき/rule known であるべき:\n{}",
        bad.join("\n")
    );
}

fn assert_not_denied(fx: &Fx, cmds: &[&str]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let (denied, _, out) = fx.run(c);
            denied.then(|| format!("{c:?}: stdout={out}"))
        })
        .collect();
    assert!(bad.is_empty(), "deny されてはならない:\n{}", bad.join("\n"));
}

#[test]
fn kubectl_mutations_denied_when_enabled() {
    assert_denied(
        &enabled(),
        &[
            "kubectl delete pod web-1",
            "kubectl apply -f x.yaml",
            "kubectl create ns prod",
            "kubectl patch deploy web -p {}",
            "kubectl scale deploy web --replicas=0",
            "kubectl edit deploy web",
            "kubectl drain node-1",
            "kubectl rollout restart deploy web",
        ],
    );
}

#[test]
fn kubectl_reads_allowed_when_enabled() {
    assert_not_denied(
        &enabled(),
        &[
            "kubectl get pods",
            "kubectl describe pod web-1",
            "kubectl logs web-1",
            "kubectl config view",
            "kubectl auth can-i get pods",
        ],
    );
}

#[test]
fn helm_mutations_denied_reads_allowed() {
    let fx = enabled();
    assert_denied(
        &fx,
        &[
            "helm install web ./chart",
            "helm upgrade web ./chart",
            "helm uninstall web",
            "helm rollback web 1",
        ],
    );
    assert_not_denied(
        &fx,
        &["helm list", "helm status web", "helm template web ./chart"],
    );
}

#[test]
fn terraform_mutations_denied_reads_allowed() {
    let fx = enabled();
    assert_denied(
        &fx,
        &[
            "terraform apply -auto-approve",
            "terraform destroy",
            "terraform import a.b id",
            "terraform state rm a.b",
            "terraform taint a.b",
        ],
    );
    assert_not_denied(
        &fx,
        &["terraform plan", "terraform validate", "terraform show"],
    );
}

#[test]
fn aws_mutations_denied_reads_allowed() {
    let fx = enabled();
    assert_denied(
        &fx,
        &[
            "aws ec2 terminate-instances --instance-ids i-1",
            "aws s3 rm s3://b/k",
            "aws s3 rb s3://b --force",
            "aws rds delete-db-instance --db-instance-identifier x",
            "aws s3 cp a s3://b/a",
        ],
    );
    assert_not_denied(
        &fx,
        &[
            "aws ec2 describe-instances",
            "aws s3 ls",
            "aws sts get-caller-identity",
            "aws iam list-users",
        ],
    );
}

#[test]
fn gcloud_mutations_denied_reads_allowed() {
    let fx = enabled();
    assert_denied(
        &fx,
        &[
            "gcloud compute instances delete vm1",
            "gcloud container clusters create c",
            "gcloud projects delete p",
        ],
    );
    assert_not_denied(
        &fx,
        &[
            "gcloud compute instances list",
            "gcloud projects describe p",
            "gcloud config list",
        ],
    );
}

#[test]
fn sql_clients_write_or_interactive_denied_reads_allowed() {
    let fx = enabled();
    assert_denied(
        &fx,
        &[
            "psql -c 'DELETE FROM users'",
            "psql -c 'DROP TABLE users'",
            "psql -c \"UPDATE t SET a=1\"",
            "psql -c 'INSERT INTO t VALUES (1)'",
            "psql -c 'TRUNCATE t'",
            "psql -c 'ALTER TABLE t ADD c int'",
            "psql -c 'CREATE TABLE t (a int)'",
            "psql -h db.prod mydb",
            "mysql -e 'DROP DATABASE app'",
            "mysql -h db.prod app",
            "mongosh --eval 'db.users.drop()'",
            "mongosh mongodb://prod/app",
        ],
    );
    assert_not_denied(
        &fx,
        &[
            "psql -c 'SELECT 1'",
            "psql -c 'SHOW server_version'",
            "psql -c 'EXPLAIN SELECT 1'",
            "psql -c '\\dt'",
            "mysql -e 'SELECT 1'",
            "mysql -e 'SHOW TABLES'",
            "mongosh --eval 'db.users.find()'",
        ],
    );
}

#[test]
fn detected_inside_sudo_env_and_chain() {
    let fx = enabled();
    assert_denied(
        &fx,
        &[
            "sudo kubectl delete pod web-1",
            "timeout 30 kubectl delete pod web-1",
            "env FOO=1 terraform destroy",
            "cd /tmp && kubectl delete pod web-1",
            "true && helm uninstall web",
        ],
    );
    // sudo is denied unconditionally by the 2026-12-08 ruling (project_policy.rs), so a
    // sudo-prefixed read cannot be an allow control; the wrapper case uses timeout instead.
    assert_not_denied(
        &fx,
        &[
            "timeout 30 kubectl get pods",
            "env FOO=1 terraform plan",
            "cd /tmp && kubectl get pods",
        ],
    );
}

#[test]
fn each_layer_alone_enables() {
    for layer in ["baseline.toml", "user.toml"] {
        let fx = Fx::new();
        fx.write_layer(layer, ENABLED);
        assert_denied(&fx, &["kubectl delete pod web-1"]);
        assert_not_denied(&fx, &["kubectl get pods"]);
    }
    let fx = Fx::new();
    let repo = fx.repo("repoA");
    fx.write_repo_layer(&repo, ENABLED);
    let (denied, rule, out) = fx.run_in(&repo, "kubectl delete pod web-1");
    assert!(
        denied && !rule.is_empty() && rule != "unknown",
        "repo 層: {out}"
    );
    let (denied, _, out) = fx.run_in(&repo, "kubectl get pods");
    assert!(!denied, "repo 層の読み取り系対照: {out}");
}

#[test]
fn repo_layer_does_not_leak_to_other_repo_or_non_git_cwd() {
    let fx = Fx::new();
    let a = fx.repo("repoA");
    let b = fx.repo("repoB");
    fx.write_repo_layer(&a, ENABLED);
    // 対照: repo A では効く（ハーネスが層を読めていること）。
    assert!(
        fx.run_in(&a, "kubectl delete pod web-1").0,
        "対照: repo A で deny"
    );
    assert!(
        !fx.run_in(&b, "kubectl delete pod web-1").0,
        "repo B は無効"
    );
    let plain = fx.tmp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(
        !fx.run_in(&plain, "kubectl delete pod web-1").0,
        "git 外 cwd は repo 層なし"
    );
}

#[test]
fn disabled_without_layer_files_is_unchanged() {
    let fx = Fx::new();
    assert_not_denied(
        &fx,
        &[
            "kubectl delete pod web-1",
            "terraform apply",
            "helm uninstall web",
            "psql -c 'DELETE FROM t'",
            "kubectl get pods",
        ],
    );
}

#[test]
fn other_categories_do_not_enable_prod_destructive() {
    let fx = Fx::new();
    fx.write_layer("baseline.toml", "deny = [\"secrets\"]\n");
    assert_not_denied(&fx, &["kubectl delete pod web-1"]);
}

#[test]
fn broken_layer_denies_only_category_commands() {
    for (name, body) in [
        ("invalid toml", "deny = ["),
        ("unknown key allow", "allow = [\"prod_destructive\"]\n"),
        ("unknown category", "deny = [\"no_such_category\"]\n"),
    ] {
        let fx = Fx::new();
        fx.write_layer("user.toml", body);
        let (denied, rule, out) = fx.run("kubectl delete pod web-1");
        assert!(
            denied && !rule.is_empty() && rule != "unknown",
            "{name}: deny されるべき: {out}"
        );
        let (denied, _, out) = fx.run("terraform destroy");
        assert!(denied, "{name}: terraform destroy も deny: {out}");
        assert_not_denied(&fx, &["ls", "cargo test"]);
    }
}
