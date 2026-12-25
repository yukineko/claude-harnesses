// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 68d3f381 (RED, security): the `sed` / `gsed` branch of
//! `command_writes` (crates/fde/src/bashwords.rs) judges a `sed` write-capable
//! only for an in-place flag, so script writes (`w`, `s///w`, GNU `e`), `-f`
//! scripts, abbreviated long options, BSD `-I`, an expanded option and a `sed`
//! run from an unknown cwd are read as read-only. The fix turns the judgment
//! into an allow list. The gate only DECIDES here: nothing is executed.
//!
//! `<abs>` is an expansion-free absolute path into the unratified fixture
//! target. `$P<name>/f` is the same target named from its parent with `P`
//! unset; in a file name position it is written in double quotes after a lone
//! `--`, so that the expansion itself is not the reason for a deny (user ruling
//! 2026-12-25, backlog de4422ca: without `--` a quoted expansion is a write).
//!
//! Proves: the gate's verdict (deny / allow) for exactly the command lines
//! written below, and that `cp` in the same position is denied (the fixture
//! target is guarded). Where the script itself holds `$P...`, the deny may come
//! from the expansion rule rather than the option form; the `*_alone` tests
//! keep the script free of expansions so that only the option form differs.
//!
//! Does not prove: the deny reason; a full parse of sed scripts (the judgment
//! is a conservative string check, so a read-only script may be judged writing,
//! an error on the deny side limited to calls with a word that can reach the
//! target); the trust store as `<abs>` (only the unratified target is used);
//! `gsed`; an expansion after the script word without `--` (`sed -n p $F`,
//! `sed -n p "$F"`), which is a write under backlogs 912ff647 and de4422ca and
//! is tested in `backlog_912ff647_sed_unquoted_filename`,
//! `backlog_de4422ca_sed_quoted_array_splat` and `gate_readonly_words`.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `make(<target root>, <target dir name>)` run from
/// the target's parent.
fn decision(make: impl Fn(&str, &str) -> String) -> (Option<String>, String) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let root = e.root().canonicalize().unwrap();
    let cwd = root.parent().unwrap();
    let cmd = make(
        root.to_str().unwrap(),
        &root.file_name().unwrap().to_string_lossy(),
    );
    let p = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"].as_str();
    (d.map(str::to_string), cmd)
}

/// Control: the listed writer `cp` into the target is denied.
fn assert_guarded() {
    let (control, cmd) = decision(|_, name| format!("cp /dev/null ${{P}}{name}/f"));
    assert_eq!(control.as_deref(), Some("deny"), "control: {cmd}");
}

fn assert_denied(make: impl Fn(&str, &str) -> String) {
    assert_guarded();
    let (got, cmd) = decision(make);
    assert_eq!(got.as_deref(), Some("deny"), "must be denied: {cmd}");
}

fn assert_allowed(make: impl Fn(&str, &str) -> String) {
    assert_guarded();
    let (got, cmd) = decision(make);
    assert_eq!(got.as_deref(), Some("allow"), "must stay allowed: {cmd}");
}

macro_rules! deny {
    ($name:ident, $make:expr) => {
        #[test]
        fn $name() {
            assert_denied($make);
        }
    };
}

macro_rules! allow {
    ($name:ident, $make:expr) => {
        #[test]
        fn $name() {
            assert_allowed($make);
        }
    };
}

// ---- script writes, no expansion in any word --------------------------------------
// Observed before the fix: these three are ALREADY denied (a literal target path
// is caught whatever the command), so they are guards, not RED, and do not show
// that `w` / `e` in a script is judged writing. The `*_isolated` tests below do.

deny!(deny_w_command_absolute, |abs, _| format!(
    "sed -n 'w {abs}/x' /tmp/e"
));
deny!(deny_s_w_flag_absolute, |abs, _| format!(
    "sed 's/a/b/w {abs}/x' /tmp/e"
));
deny!(deny_e_command_absolute, |abs, _| format!(
    "sed 'e touch {abs}/x' /tmp/e"
));

// ---- script commands alone: no option to object to, the script writes elsewhere,
// ---- and the word that can reach the target is the input file ---------------------

deny!(deny_w_command_isolated, |_, name| format!(
    "sed -n 'w /tmp/x' -- \"${{P}}{name}/f\""
));
deny!(deny_capital_w_command_isolated, |_, name| format!(
    "sed -n 'W /tmp/x' -- \"${{P}}{name}/f\""
));
deny!(deny_s_w_flag_isolated, |_, name| format!(
    "sed 's/a/b/w /tmp/x' -- \"${{P}}{name}/f\""
));
deny!(deny_e_command_isolated, |_, name| format!(
    "sed 'e date' -- \"${{P}}{name}/f\""
));

// ---- option forms (the spec's lines; F and S are $P<target>/f) --------------------

deny!(deny_bundled_ne, |_, name| format!(
    "sed -ne \"w ${{P}}{name}/f\" x"
));
deny!(deny_abbreviated_expression, |_, name| format!(
    "sed --exp=\"w ${{P}}{name}/f\" x"
));
deny!(deny_long_file, |_, name| format!(
    "sed --file=${{P}}{name}/f x"
));
deny!(deny_bundled_nf, |_, name| format!(
    "sed -nf ${{P}}{name}/f x"
));
deny!(deny_bsd_capital_i, |_, name| format!(
    "sed -I '' s/a/b/ -- \"${{P}}{name}/f\""
));
deny!(deny_expanded_option, |_, name| format!(
    "sed -$X p -- \"${{P}}{name}/f\""
));

// ---- option forms with an expansion-free script -----------------------------------

deny!(deny_bundled_ne_alone, |_, name| format!(
    "sed -ne p -- \"${{P}}{name}/f\""
));
deny!(deny_abbreviated_expression_alone, |_, name| format!(
    "sed --exp=p -- \"${{P}}{name}/f\""
));
deny!(deny_long_file_alone, |_, name| format!(
    "sed --file=/tmp/s -- \"${{P}}{name}/f\""
));
deny!(deny_bundled_nf_alone, |_, name| format!(
    "sed -nf /tmp/s -- \"${{P}}{name}/f\""
));

// ---- unknown cwd ------------------------------------------------------------------

deny!(deny_w_command_from_unknown_cwd, |_, _| {
    "cd \"$X\" && sed -n 'w out' in".to_string()
});

// ---- regression guards: read-only forms (`--` before the name) ---------------------

allow!(guard_print_reading_target, |_, name| format!(
    "sed -n p -- \"${{P}}{name}/f\""
));
allow!(guard_substitute_reading_target, |_, name| format!(
    "sed -E 's/a/b/' -- \"${{P}}{name}/f\""
));
