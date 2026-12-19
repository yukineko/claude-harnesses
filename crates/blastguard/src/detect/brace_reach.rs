//! Over-limit brace redirect targets, read as a form to refuse (review 14c F1 / J1;
//! `docs/specs/blastguard-policy.md` section 0 step 2).
//!
//! A redirect word whose brace expansion exceeds the bound (`BRACE_TARGET_MAX` in
//! `redirect.rs`) is not enumerated: `redirect.rs` judges the spellings one group at a
//! time. That misses a JOINT choice across groups (`/{a,e}{b,tc}{,1}{,2}{,3}{,4}{,5}/x`
//! spells `/etc/x` only when the first two groups are chosen together). The product is
//! too big to list, but "can ANY combination spell something protected" does not need a
//! list: the word is a concatenation of finite sets of strings, so a pattern is matched
//! against ALL of its spellings at once by carrying the set of partial matches through
//! each piece (an NFA pass). Cost: the total length of the alternatives times the number
//! of patterns -- polynomial, never the product.
//!
//! The answer is an over-approximation by design (the word may only be able to spell the
//! pattern, the line may never write there), so it is NOT reported as "writes /etc/x".
//! It is the section 0 step 2 verdict: a complex form that may harm what the policy
//! protects, refused with the complex-form reason ("この形は受け付けない...").
//! [`refusal`] is called from `complex.rs`, which runs after the detector had its say, so
//! a spelling the detector can name keeps its section 2 reason.
//!
//! Patterns (lowercased: the filesystems are case-insensitive, as `protected_write` is):
//! * each system directory at the START of the word (`/etc/...`);
//! * `.git` as a path component, anywhere;
//! * every protected name of `exclude::PROTECTED_GLOBS` (leading `**/` and trailing `/**`
//!   removed, cut at the first wildcard) and of `rules/protected_write.toml` (home init
//!   files, hook dirs), as a component at the start of a component.
//!
//! NOT covered, stated rather than assumed: a `..` component that a group spells
//! (`/tmp/{.,x}{.,y}.../etc/x`); a protected path reached through a symlink; a name of a
//! glob whose literal prefix is empty (`**/*.pem` style -- none exists in the list today).
//! The one-group-at-a-time candidates of `redirect.rs` still judge those they can spell.
//! Unreadable pattern sources fail closed (the word may reach protected).

use super::redirect::{
    expand_redirect_braces, home_prefixed, line_append_targets, line_targets, parse_brace_pieces,
    redirect_targets, BracePiece,
};
use std::sync::OnceLock;

/// Stand for "start of the word" / "end of the word" in the matched stream.
const START: char = '\u{2}';
const END: char = '\u{3}';

/// The reason suffix of the refusal.
const WHY: &str = "ブレース展開が多すぎて書き込み先を決められず、守る対象に届きうる";

/// `Some(why)` when a redirect target of `cmd` is an over-limit brace word that may spell
/// a protected path (or whose spelling the line leaves undetermined under HOME).
pub(super) fn refusal(cmd: &str) -> Option<&'static str> {
    if !cmd.contains('{') {
        return None;
    }
    let mut raws = line_targets(cmd, redirect_targets);
    raws.extend(line_append_targets(cmd));
    raws.iter().any(|r| may_reach_protected(r)).then_some(WHY)
}

/// Can some spelling of the over-limit brace word `raw` be protected? A word the bounded
/// expander reads in full (`Ok`) is judged spelling by spelling elsewhere: `false`.
fn may_reach_protected(raw: &str) -> bool {
    if !raw.contains('{') || expand_redirect_braces(raw).is_ok() {
        return false;
    }
    let pieces = parse_brace_pieces(raw);
    if !pieces.iter().any(|p| matches!(p, BracePiece::Group { .. })) {
        // Past the bound, yet no group could be read: under HOME it may be an init file.
        return home_prefixed(raw);
    }
    let Some(pats) = patterns() else {
        return true;
    };
    let mut states = vec![0u128; pats.len()];
    if feed(pats, &mut states, START) {
        return true;
    }
    for piece in &pieces {
        match piece {
            BracePiece::Lit(s) => {
                if feed_str(pats, &mut states, s) {
                    return true;
                }
            }
            BracePiece::Group { alts, may_be_empty } => {
                let mut merged = if *may_be_empty {
                    states.clone()
                } else {
                    vec![0u128; pats.len()]
                };
                for alt in alts {
                    let mut branch = states.clone();
                    if feed_str(pats, &mut branch, alt) {
                        return true;
                    }
                    for (m, b) in merged.iter_mut().zip(&branch) {
                        *m |= *b;
                    }
                }
                states = merged;
            }
        }
    }
    feed(pats, &mut states, END)
}

/// A pattern as Shift-And masks: `masks[c]` has bit `j` set when the pattern's `j`-th
/// char is `c`. The state of a pattern is the set of its prefix lengths matched so far
/// (bit `j`: `j + 1` chars), which restarts at every char, so the match may begin anywhere.
struct Pat {
    masks: std::collections::HashMap<char, u128>,
    last: u128,
}

fn feed_str(pats: &[Pat], states: &mut [u128], s: &str) -> bool {
    s.chars()
        .filter(|c| !matches!(c, '"' | '\'' | '\\'))
        .any(|c| feed(pats, states, c.to_ascii_lowercase()))
}

/// Carry every pattern's partial-match set through the char `c`. `true`: a pattern
/// matched completely.
fn feed(pats: &[Pat], states: &mut [u128], c: char) -> bool {
    for (pat, st) in pats.iter().zip(states.iter_mut()) {
        let m = pat.masks.get(&c).copied().unwrap_or(0);
        *st = ((*st << 1) | 1) & m;
        if *st & pat.last != 0 {
            return true;
        }
    }
    false
}

fn patterns() -> Option<&'static Vec<Pat>> {
    static P: OnceLock<Option<Vec<Pat>>> = OnceLock::new();
    P.get_or_init(|| {
        build_patterns().map(|v| {
            v.iter()
                .map(|s| {
                    // A pattern past 127 chars is cut: a shorter pattern matches MORE.
                    let chars: Vec<char> = s.chars().take(127).collect();
                    let mut masks: std::collections::HashMap<char, u128> = Default::default();
                    for (j, c) in chars.iter().enumerate() {
                        *masks.entry(*c).or_insert(0) |= 1u128 << j;
                    }
                    Pat {
                        masks,
                        last: 1u128 << (chars.len() - 1),
                    }
                })
                .collect()
        })
    })
    .as_ref()
}

fn build_patterns() -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for d in crate::scope::SYSTEM_DIRS {
        let d = d.to_ascii_lowercase();
        out.push(format!("{START}{d}/"));
        out.push(format!("{START}{d}{END}"));
    }
    // (name, the name must END its component)
    let mut names: Vec<(String, bool)> = vec![(".git".to_string(), true)];
    for e in crate::protected_write::protected_name_entries()? {
        names.push((e, true));
    }
    for g in crate::exclude::PROTECTED_GLOBS {
        let g = g.strip_prefix("**/").unwrap_or(g);
        let g = g.strip_suffix("/**").unwrap_or(g);
        let (lit, bound) = match g.find(['*', '?', '[', '{']) {
            Some(i) => (&g[..i], false),
            None => (g, true),
        };
        if !lit.is_empty() {
            names.push((lit.to_string(), bound));
        }
    }
    for (name, bound) in names {
        let name = name.trim_matches('/').to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let begins = [format!("/{name}"), format!("{START}{name}")];
        for b in &begins {
            if bound {
                out.push(format!("{b}/"));
                out.push(format!("{b}{END}"));
            } else {
                out.push(b.clone());
            }
        }
    }
    out.sort();
    out.dedup();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::may_reach_protected as reach;

    #[test]
    fn a_joint_choice_across_groups_is_found() {
        assert!(reach("/{a,e}{b,tc}{,1}{,2}{,3}{,4}{,5}/x"));
        assert!(reach("~/{a,.z}{b,shrc}{,x}{,y}{,z}{,w}{,v}"));
    }

    #[test]
    fn a_numeric_run_at_the_top_component_may_be_empty() {
        assert!(reach("/{1..100}etc/x"));
    }

    #[test]
    fn ordinary_outputs_are_not_reached() {
        assert!(!reach("out{1..100}.txt"));
        assert!(!reach("~/work/{a,b}{1..50}.txt"));
        assert!(!reach(
            "/tmp/x/{a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}{o,p}.log"
        ));
        assert!(!reach("~/\\{1..100}"));
    }

    #[test]
    fn a_word_the_expander_reads_whole_is_not_this_modules() {
        assert!(!reach("/{etc,x}/f"));
    }

    #[test]
    fn a_long_comma_list_with_more_groups_is_fast_and_decided() {
        let list: Vec<String> = (0..300).map(|i| format!("w{i}")).collect();
        let w = format!("/tmp/q/{{{}}}{}", list.join(","), "{a,b}".repeat(8));
        let t = std::time::Instant::now();
        assert!(!reach(&w));
        assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
    }

    #[test]
    fn pathological_words_are_fast() {
        let t = std::time::Instant::now();
        assert!(!reach("/tmp/q/{1..100000}"));
        let twenty = format!("/tmp/q/{}", "{a,b}".repeat(20));
        assert!(!reach(&twenty));
        assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
    }
}
