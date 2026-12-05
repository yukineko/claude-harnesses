//! Ruling 2026-12-05 (`node` is always Allow) covers the real `node` binary,
//! not a file this very command line created under that name
//! (`ln -s /bin/rm ./node; ./node -rf ~`, `cp /bin/sh ./node && ./node x.sh`,
//! `mv a.txt node; ./node`). [`line_creates_node`] says whether an EARLIER
//! command of the line may have created a file whose basename is `node`.
//! Anything it cannot read (a non-literal word of a writer) counts as creating.

use super::{SimpleCommand, Value};

/// Verbs that create or replace a file at one of their operands.
const CREATORS: &[&str] = &[
    "cp", "gcp", "mv", "gmv", "ln", "gln", "install", "ginstall", "tee", "touch", "dd", "rsync",
    "ditto", "curl", "wget",
];

fn is_node_path(v: &Value) -> Option<bool> {
    match v {
        Value::Literal(p) => Some(p.rsplit('/').next() == Some("node")),
        _ => None,
    }
}

/// True when a command before index `idx` is a creator verb with a `node`-named
/// (or unreadable) operand, or redirects output to a `node`-named file.
pub(super) fn line_creates_node(commands: &[SimpleCommand], idx: usize) -> bool {
    commands.iter().take(idx).any(|c| {
        let redirected = c.redirects.iter().any(|r| match &r.target {
            super::RedirTarget::Path(v) => is_node_path(v) != Some(false),
            _ => false,
        });
        let head = match c.argv.first().map(|w| &w.value) {
            Some(Value::Literal(h)) => h.rsplit('/').next().unwrap_or(h).to_string(),
            Some(_) => return true,
            None => return redirected,
        };
        redirected
            || (CREATORS.contains(&head.as_str())
                && c.argv
                    .iter()
                    .skip(1)
                    .any(|w| is_node_path(&w.value) != Some(false)))
    })
}
