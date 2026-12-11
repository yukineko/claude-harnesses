//! Variants of git's global options when a single-valued one is repeated, split out of
//! `write_targets` (file-growth cap).

/// Global options git takes once, with the last occurrence winning (data).
const SINGLE_VALUE_GLOBALS: &[&str] = &["--work-tree", "--git-dir"];

/// One variant of `globals` per occurrence of each repeated
/// [`SINGLE_VALUE_GLOBALS`] option, keeping only that occurrence of it; the
/// single variant `globals` when nothing is repeated.
pub(super) fn repeated_option_variants(globals: &[&str]) -> Vec<Vec<String>> {
    // (option, start, len) of every occurrence.
    let mut spans: Vec<(&str, usize, usize)> = Vec::new();
    let mut i = 0;
    while i < globals.len() {
        let g = globals[i];
        let hit = SINGLE_VALUE_GLOBALS
            .iter()
            .find(|o| g == **o || g.strip_prefix(**o).is_some_and(|r| r.starts_with('=')));
        let len = match hit {
            Some(o) if g == *o => 2,
            _ => 1,
        };
        let len = len.min(globals.len() - i);
        if let Some(o) = hit {
            spans.push((o, i, len));
        } else if matches!(g, "-C" | "-c" | "--namespace") {
            i += 2;
            continue;
        }
        i += len;
    }
    let mut out: Vec<Vec<String>> = Vec::new();
    for opt in SINGLE_VALUE_GLOBALS {
        let occ: Vec<&(&str, usize, usize)> = spans.iter().filter(|s| s.0 == *opt).collect();
        if occ.len() < 2 {
            continue;
        }
        for keep in &occ {
            let mut v: Vec<String> = Vec::new();
            let mut at = 0;
            while at < globals.len() {
                if let Some(s) = occ.iter().find(|s| s.1 == at) {
                    if s.1 != keep.1 {
                        at += s.2;
                        continue;
                    }
                }
                v.push(globals[at].to_string());
                at += 1;
            }
            out.push(v);
        }
    }
    if out.is_empty() {
        out.push(globals.iter().map(|g| (*g).to_string()).collect());
    }
    out
}
