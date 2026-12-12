// Shared helpers for the fde-deliver4 tests. Integration-test helper: unwrap/expect/panic are intended.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md section 2(a)).
//!
//! A test file declares `mod common; mod deliver_support; mod deliver2_support;
//! mod deliver4_support;`. The ledger is written directly (`fde evidence` is
//! never called, A1). This module adds the span reading of commands that hold
//! CR (`md_span` turns CR LF and LF into one space and a lone CR into its
//! visible form, text.rs `md_span`), a pair checker that includes the absence
//! of words, and the normalization of fde-deliver4 R5/R6 (every 40-hex commit
//! id and every temp path replaced by a placeholder).

use crate::deliver2_support::*;
use crate::deliver_support::*;

/// A command as it reads inside a code span of test-spec.md.
pub fn span4(s: &str) -> String {
    s.replace("\r\n", " ")
        .replace('\n', " ")
        .replace('\r', "<U+000D>")
        .replace('\t', "<U+0009>")
}

/// Whole cell of traceability.csv and whole code span of test-spec.md.
pub fn assert_pair4(d: &Docs, cmd: &str, want: &str) {
    assert_cell(d, cmd, want);
    assert_spans(d, &span4(cmd), &span4(want));
}

/// Run the (command, expected cell) pairs through `fde deliver`, check cells and
/// spans, then check that none of `absent` appears in any of the three documents.
pub fn check4(pairs: &[(&str, &str)], absent: &[&str]) -> Docs {
    let cmds: Vec<&str> = pairs.iter().map(|(c, _)| *c).collect();
    let d = fixture("s", &["a"], &cmds).deliver_docs();
    for (cmd, want) in pairs {
        assert_pair4(&d, cmd, want);
    }
    for w in absent {
        assert_absent(&d, w);
    }
    d
}

/// `check4` plus: no `sekretvalue` word in any of the three documents.
pub fn check_secrets4(pairs: &[(&str, &str)]) -> Docs {
    check4(pairs, &["sekretvalue"])
}

/// Replace every maximal run of exactly 40 hex digits with `<HEAD40>` and every
/// path in `paths` with `<PATH>` (F10: the one normalization of R5/R6).
pub fn normalize(text: &str, paths: &[&str]) -> String {
    let mut t = text.to_string();
    for p in paths {
        if !p.is_empty() {
            t = t.replace(p, "<PATH>");
        }
    }
    let cs: Vec<char> = t.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i].is_ascii_hexdigit() {
            let mut j = i;
            while j < cs.len() && cs[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j - i == 40 {
                out.push_str("<HEAD40>");
            } else {
                out.extend(&cs[i..j]);
            }
            i = j;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

/// sha256 (hex) of the normalized text.
pub fn norm_sha(text: &str, paths: &[&str]) -> String {
    sha256_hex(normalize(text, paths).as_bytes())
}

/// Path string forms of a directory: as given and canonicalized (macOS /private).
pub fn path_forms(p: &std::path::Path) -> Vec<String> {
    let mut v = vec![p.to_string_lossy().into_owned()];
    if let Ok(c) = p.canonicalize() {
        let c = c.to_string_lossy().into_owned();
        if !v.contains(&c) {
            v.push(c);
        }
    }
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    v
}
