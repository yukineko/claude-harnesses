// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R5 of spec fde-deliver3: a home path inside a URL keeps its slash. When the
//! text that becomes `~` directly follows the `//` of a `file` URL, the
//! authority of a `file` URL, `vscode://file` or `vscode-insiders://file`, the
//! replacement is `/~`; everywhere else it is `~`.
//! Run: `cargo test -p fde --test deliver3_url_look`.
//!
//! Commands are recorded as RED then GREEN (ledger written directly, A1: no
//! `fde evidence` inside a CMD) and whole cells are compared. `alice` must be
//! in none of the three documents and no cell contains `file://~`.
//!
//! Fails today: every `file://` / `vscode://` case (the slash is eaten:
//! `file://~/proj`), and the HOME case with a `file:///` prefix. Passes today:
//! the controls, and `ls /opt/deliver3home/proj` becoming `ls ~/proj`.

mod common;
mod deliver2_support;
mod deliver3_support;
mod deliver_support;
use deliver2_support::*;
use deliver3_support::*;
use deliver_support::*;

#[test]
fn a_home_path_after_a_file_url_authority_keeps_the_slash() {
    let d = check(
        &[
            ("ls file:///Users/alice/proj", "ls file:///~/proj"),
            (
                "open file://localhost/Users/alice/proj",
                "open file://localhost/~/proj",
            ),
            (
                "open file://example.org//Users/alice/proj",
                "open file://example.org/~/proj",
            ),
            (
                "open vscode://file/Users/alice/proj",
                "open vscode://file/~/proj",
            ),
            (
                "open vscode-insiders://file/Users/alice/proj",
                "open vscode-insiders://file/~/proj",
            ),
            (
                "ls file:///System/Volumes/Data/Users/alice/proj",
                "ls file:///~/proj",
            ),
            ("ls file:///Users/alice", "ls file:///~"),
        ],
        &["alice"],
    );
    assert!(
        cells(&d).iter().all(|c| !c.contains("file://~")),
        "no cell contains file://~: {:?}",
        cells(&d)
    );
}

#[test]
fn the_home_directory_from_the_environment_keeps_the_slash_in_a_url() {
    // HOME is set to a directory outside /Users, /home and the target.
    let home = "/opt/deliver3home";
    let pairs = [
        ("ls file:///opt/deliver3home/proj", "ls file:///~/proj"),
        ("ls /opt/deliver3home/proj", "ls ~/proj"),
    ];
    let cmds: Vec<&str> = pairs.iter().map(|(c, _)| *c).collect();
    let fx = fixture("s", &["a"], &cmds);
    let od = out_dir();
    let o = fx.deliver_with(&fx.root, &[], &od.path, &[("HOME", home)]);
    assert_ok_three(&o, &od.path);
    let d = docs(&od.path);
    for (cmd, want) in pairs {
        assert_pair(&d, cmd, want);
    }
    assert_absent(&d, "deliver3home");
    assert!(
        cells(&d).iter().all(|c| !c.contains("file://~")),
        "no cell contains file://~: {:?}",
        cells(&d)
    );
}

#[test]
fn controls() {
    let d = check(
        &[
            ("ls /Users/alice/proj", "ls ~/proj"),
            ("cd ~/proj", "cd ~/proj"),
            ("ls file:///opt/other/proj", "ls file:///opt/other/proj"),
        ],
        &["alice"],
    );
    assert!(
        cells(&d).iter().all(|c| !c.contains("file://~")),
        "no cell contains file://~: {:?}",
        cells(&d)
    );
}
