// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-deliver4: a personal path under a `/Volumes/<volume>` prefix
//! is redacted to `~` when (a) the volume name contains blanks, and (b) the
//! separators of the prefix are written `%2F` / `%2f` mixed with `/`.
//! Run: `cargo test -p fde --test deliver4_volumes`.
//!
//! Ledger written directly (A1); whole cells of traceability.csv and whole code
//! spans of test-spec.md; the word `alice` must not survive in any document
//! where the group redacts it.
//!
//! Fails today: the blank-volume group and the `%2F`-volume group. Passes today
//! (to be reported): the controls and the negative controls.

mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;
use deliver4_support::*;

#[test]
fn a_volume_name_with_blanks_is_part_of_the_prefix() {
    check4(
        &[
            ("ls /Volumes/Macintosh HD/Users/alice/x", "ls ~/x"),
            ("ls \"/Volumes/My Backup Disk/Users/alice\"", "ls \"~\""),
            ("cat /Volumes/Macintosh HD/home/alice/n.txt", "cat ~/n.txt"),
        ],
        &["alice"],
    );
}

#[test]
fn the_volume_prefix_separators_may_be_percent_encoded_slashes() {
    check4(
        &[
            ("ls %2FVolumes%2FV%2FUsers%2Falice", "ls ~"),
            ("ls %2F.%2FVolumes/V/Users/alice", "ls ~"),
            ("ls /Volumes%2FV/Users/alice", "ls ~"),
        ],
        &["alice"],
    );
}

#[test]
fn a_word_before_the_encoded_volume_prefix_keeps_it_unchanged() {
    let c = "ls src%2FVolumes%2FV%2FUsers%2Falice";
    check4(&[(c, c)], &[]);
}

#[test]
fn negative_controls_are_not_changed() {
    check4(
        &[
            ("ls /Volumes/Data/x", "ls /Volumes/Data/x"),
            ("ls %2FVolumes%2FData%2Fx", "ls %2FVolumes%2FData%2Fx"),
            (
                "ls /Volumes/Macintosh HD/Documents/x",
                "ls /Volumes/Macintosh HD/Documents/x",
            ),
        ],
        &[],
    );
}

#[test]
fn a_blank_before_the_users_prefix_ends_the_volume_name() {
    // The prefix is not a volume; only the home path is replaced.
    check4(
        &[(
            "ls /Volumes/Macintosh HD /Users/alice",
            "ls /Volumes/Macintosh HD ~",
        )],
        &["alice"],
    );
}

#[test]
fn old_shape_controls_stay() {
    check4(
        &[
            ("ls /Volumes/V/Users/alice", "ls ~"),
            ("ls /System/Volumes/Data/Users/alice", "ls ~"),
            ("ls /Users/alice", "ls ~"),
        ],
        &["alice"],
    );
}
