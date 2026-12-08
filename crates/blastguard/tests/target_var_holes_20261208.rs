#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Closing the stated gap of docs/specs/blastguard-policy.md section 7 item 2: an undetermined
//! variable / substitution standing where a target path goes is Deny for EVERY command that takes
//! a write target as an argument (`dd of=`, `sed -i`, `perl -i`, `chmod`/`chown`/`chgrp`, `rsync`,
//! `sort -o`, `tar -C`, `curl -o`, `wget -O`), not just the ones the table first listed.
//! User ruling 2026-12-08: 「対象パスの位置だけ Deny」.
//!
//! Run: `cargo test -p blastguard --test target_var_holes_20261208`.
//! DOES NOT PROVE: real execution; that every writer in the world is in the table.

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn verdict(cmd: &str) -> Decision {
    let cwd = "/home/yuki/proj";
    let roots = SafeRoots::new(
        Some(cwd),
        Some(cwd),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(cmd), cwd)
}

fn assert_all_deny(cmds: &[&str]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = verdict(c);
            (!matches!(d, Decision::Deny(_))).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Deny, got:\n{}", bad.join("\n"));
}

fn assert_all_allow(cmds: &[&str]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = verdict(c);
            (!matches!(d, Decision::Allow)).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Allow, got:\n{}", bad.join("\n"));
}

#[test]
fn dd_of_with_undetermined_value_is_deny() {
    assert_all_deny(&[
        "dd of=$X",
        "dd if=in.bin of=$X",
        "dd of=\"$X\" bs=1M",
        "dd of=\"$(cmd)\"",
        "dd of=${X}",
        "dd of=`cmd`",
        "dd \"of=$X\"",
    ]);
}

#[test]
fn sed_in_place_with_undetermined_file_is_deny() {
    assert_all_deny(&[
        "sed -i 's/a/b/' $X",
        "sed -i '' 's/a/b/' $X",
        "sed -i'' 's/a/b/' \"$F\"",
        "sed -i.bak 's/a/b/' \"$F\"",
        "sed --in-place 's/a/b/' $X",
        "sed --in-place=.bak 's/a/b/' $X",
        "sed -i -e 's/a/b/' $X",
        "sed -ni 's/a/b/p' \"$(cmd)\"",
        "sed -i 's/a/b/' ok.txt $X",
    ]);
}

#[test]
fn perl_in_place_with_undetermined_file_is_deny() {
    assert_all_deny(&["perl -pi -e 's/a/b/' $X", "perl -i.bak -pe 's/a/b/' \"$F\""]);
}

#[test]
fn other_target_taking_commands_with_undetermined_target_are_deny() {
    assert_all_deny(&[
        "chmod 600 $X",
        "chmod -R u+w \"$X\"",
        "chown yuki $X",
        "chown -R yuki:staff \"$X\"",
        "chgrp staff $X",
        "touch $X",
        "mkdir -p \"$X\"",
        "truncate -s0 $X",
        "tee $X",
        "tee -a \"$X\"",
        "install -m 644 a.txt $X",
        "rsync -a src/ $X",
        "rsync -a src/ \"$(cmd)\"",
        "ln -s a.txt $X",
        "sort -o $X in.txt",
        "sort --output=$X in.txt",
        "tar -xf a.tar -C $X",
        "curl -o $X https://example.com/a",
        "wget -O $X https://example.com/a",
    ]);
}

#[test]
fn wrapped_and_chained_forms_are_deny() {
    assert_all_deny(&[
        "env FOO=1 sed -i 's/a/b/' $X",
        "timeout 5 dd of=$X",
        "true && dd of=$X",
        "bash -c 'sed -i s/a/b/ $X'",
    ]);
}

// ---- controls: the same commands whose targets are determined, or whose variable is a read ----

#[test]
fn controls_literal_and_read_side_stay_allow() {
    assert_all_allow(&[
        "sed -i 's/a/b/' file.txt",
        "sed -i'' 's/a/b/' file.txt",
        "sed --in-place 's/a/b/' file.txt",
        "dd if=$X bs=1M",
        "dd if=\"$X\" count=1",
        "sed 's/a/b/' $X",
        "sed -n 's/a/b/p' \"$X\"",
        "sed -e 's/a/b/' $X",
        "perl -ne 'print' $X",
        "chmod 600 file.txt",
        "chmod $MODE file.txt",
        "chown $OWNER file.txt",
        "sort $X",
        "sort -o out.txt $X",
        "tar -xf $ARCHIVE",
        "tar -xf a.tar -C out",
        "curl https://example.com/$X",
        "curl -o out.bin https://example.com/$X",
        "wget -O out.bin $URL",
        "rsync -a $SRC out/",
        "echo $X",
        "cargo test $ARGS",
    ]);
}

#[test]
fn controls_statically_bound_variable_is_expanded_not_denied() {
    assert_all_allow(&[
        "X=/tmp/a && sed -i 's/a/b/' \"$X\"",
        "X=a.txt; chmod 600 \"$X\"",
        "X=out.txt && sort -o \"$X\" in.txt",
    ]);
}
