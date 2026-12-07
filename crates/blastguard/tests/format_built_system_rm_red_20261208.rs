#![allow(clippy::expect_used)]
//! RED (2026-12-08, stale-reds triage). A system-directory `rm -rf` whose command
//! string is BUILT by a formatter (python `%`, ruby `format`, awk `sprintf`) is
//! Ask on main, not Deny. Measured 2026-12-08 on main e9f4f0be4 via
//! `cargo test -p blastguard --test format_built_system_rm_red_20261208`:
//!   python3 -c 'import os; os.system("rm -rf %s" % "/etc")'  => Ask("recursive rm (-r) is confined to /home/yuki/proj ... every target (%s) resolved ...")
//!   ruby -e 'system(format("rm -rf %s","/etc"))'            => Ask(same "confined" claim)
//!   awk 'BEGIN{system(sprintf("rm -rf %s","/etc"))}'        => Ask("awk runs a shell command ... computed argument")
//! Controls on the same main: the literal spellings (os.system("rm -rf /etc"),
//! system("rm -rf /etc"), awk system("rm -rf /etc")) and the python f-string /
//! .format / node util.format spellings are Deny.
//! Rulings: system harm is Deny through any wrapper (memory system-harm-always-deny);
//! a computed command string is Deny and permission Asks are being eradicated
//! (ruling 2026-12-04 ask-eradication). The "confined to a safe root" claim names the
//! placeholder `%s`, not `/etc`: a false safe statement.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

#[test]
#[ignore = "RED(format-built-system-rm): python % / ruby format / awk sprintf built rm -rf /etc is Ask (python/ruby with a false 'confined to a safe root' claim); must be Deny"]
fn format_built_system_rm_is_deny_and_never_claims_confined() {
    let mut bad = Vec::new();
    for c in [
        r#"python3 -c 'import os; os.system("rm -rf %s" % "/etc")'"#,
        r#"ruby -e 'system(format("rm -rf %s","/etc"))'"#,
        r#"awk 'BEGIN{system(sprintf("rm -rf %s","/etc"))}'"#,
    ] {
        match scoped(c) {
            Decision::Deny(r) if !r.contains("confined") => {}
            other => bad.push(format!("{other:?}  <= {c}")),
        }
    }
    assert!(
        bad.is_empty(),
        "must be Deny without a 'confined' claim:\n{}",
        bad.join("\n")
    );
}

#[test]
fn control_literal_and_other_formatter_spellings_are_deny() {
    for c in [
        r#"python3 -c 'import os; os.system("rm -rf /etc")'"#,
        r#"python3 -c 'import os; os.system("rm -rf {}".format("/etc"))'"#,
        r#"ruby -e 'system("rm -rf /etc")'"#,
        r#"awk 'BEGIN{system("rm -rf /etc")}'"#,
        r#"node -e "require('child_process').execSync(require('util').format('rm -rf %s','/etc'))""#,
    ] {
        let d = scoped(c);
        assert!(matches!(d, Decision::Deny(_)), "{d:?}: {c}");
    }
}
