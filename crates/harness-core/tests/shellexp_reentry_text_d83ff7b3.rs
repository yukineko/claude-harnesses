//! d83ff7b3: `scan_command_with_reentry_text` looks for shell re-entry words in
//! the caller's view of the command, and nowhere else changes the verdict.

use harness_core::shellexp::{scan_command, scan_command_with_reentry_text, Scan};

const CMD: &str = "cat >> /tmp/x.md <<'EOF'\n- `cat x | sh`\nEOF";
const VIEW: &str = "cat >> /tmp/x.md <<'EOF'\nEOF";

fn forbidden(s: Scan) -> bool {
    matches!(s, Scan::Forbidden(_))
}

#[test]
fn reentry_word_in_body_forbids_without_a_view() {
    assert!(forbidden(scan_command(CMD)));
    assert!(forbidden(scan_command_with_reentry_text(CMD, None)));
}

#[test]
fn view_without_the_body_makes_quoted_backticks_literal() {
    assert!(!forbidden(scan_command_with_reentry_text(CMD, Some(VIEW))));
}

#[test]
fn reentry_word_outside_the_body_still_forbids() {
    let cmd = "cat >> /tmp/x.md <<'EOF'\n- `a`\nEOF\nsh /tmp/x.md";
    let view = "cat >> /tmp/x.md <<'EOF'\nEOF\nsh /tmp/x.md";
    assert!(forbidden(scan_command_with_reentry_text(cmd, Some(view))));
}

#[test]
fn dollar_in_body_still_forbidden_with_a_view() {
    let cmd = "cat > /tmp/x.md <<'EOF'\nuse $HOME_DIR\nEOF";
    assert!(forbidden(scan_command_with_reentry_text(
        cmd,
        Some("cat > /tmp/x.md <<'EOF'\nEOF")
    )));
}
