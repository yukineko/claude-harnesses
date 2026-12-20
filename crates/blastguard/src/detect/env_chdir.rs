//! `env -C DIR` / `--chdir`: the working directory `env` gives the command it
//! runs (split out of detect.rs; backlog 4c9b5b32 items 27-35 and 29).

/// The directory of the one plain spelling `env -C DIR cmd ...` /
/// `env --chdir DIR cmd` / `env --chdir=DIR cmd` (env the first word, the
/// chdir its first option, DIR an absolute path of plain characters, the next
/// word the command). Anything else is None, and `env_changes_dir` keeps the
/// base unknown (backlog 4c9b5b32 item 29). A `..` in DIR is collapsed
/// lexically like a `cd` (`/usr/../etc` is `/etc`, item 50); a `..` that
/// survives is None.
pub(super) fn env_literal_chdir(seg: &str) -> Option<(String, String)> {
    let mut words = seg.split_whitespace();
    if words.next()? != "env" {
        return None;
    }
    let opt = words.next()?;
    let dir = match opt.strip_prefix("--chdir=") {
        Some(d) => d,
        None if opt == "-C" || opt == "--chdir" => words.next()?,
        None => return None,
    };
    let plain = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+@:".contains(c))
    };
    let rest: Vec<&str> = words.collect();
    let cmd = rest.first()?;
    let dir = crate::exclude::normalize(dir);
    (dir.starts_with('/')
        && plain(&dir)
        && !dir.split('/').any(|p| p == "..")
        && !cmd.starts_with('-')
        && !cmd.contains('='))
    .then(|| (dir, rest.join(" ")))
}

/// True when the segment may run a program through `env` with a working-directory
/// option, so the command runs in a directory the cwd walk does not model
/// (backlog 4c9b5b32 items 27/28). Restrictive by construction: ANY word after
/// an `env` program word counts when it is a short-option word holding `C`
/// (`-C`, `-iC`, `-uC`), `--chdir`/`--chdir=…`, or a `--` word holding `C`
/// (BSD env has no long options and reads `--C DIR` as a bundle). No option
/// value is skipped: GNU and BSD env disagree on which words are values
/// (`--unset` takes the next word on GNU but is `-u nset` on BSD), and three
/// value-skipping scans each hid a real `-C` (reviews of 0.2.1764/1766/1768).
/// Over-matching (a `-C` that is a value, or an argument of the command run)
/// only makes the base unknown.
pub(super) fn env_changes_dir(seg: &str) -> bool {
    // Each word as (raw, spliced): `spliced` drops the quoting characters
    // `\ ' " $`, so `\env`, `e''nv`, `\-C` and `$'-C'` read as `env` / `-C`
    // (backlog 4c9b5b32 items 31/32). A dash word whose raw text expands
    // (`-$'\x43'`, `-$(echo C)`, a backtick) may become `-C`: counted too.
    let words: Vec<(&str, String)> = seg
        .split_whitespace()
        .map(|w| (w, w.chars().filter(|c| !"\\'\"$".contains(*c)).collect()))
        .collect();
    words.iter().enumerate().any(|(i, (_, w))| {
        let name = w.rsplit('/').next().unwrap_or(w);
        name == "env"
            && words[i + 1..].iter().any(|(raw, opt)| {
                // Any expanding word may become `-C`, literal dash or not
                // (`$'\055C'`, `${A:--C}`; backlog 4c9b5b32 item 33).
                // ... except a word spelled `NAME=...` with a literal name: it
                // stays an assignment after expansion (item 34: `env FOO=$X tee
                // out.log` lost its base). A brace word (`{-C,dir}`) expands
                // into words of its own (item 35).
                (raw.contains(['$', '`']) && !is_literal_assignment(raw))
                    || (raw.contains('{') && (raw.contains(',') || raw.contains("..")))
                    || opt.starts_with("--chdir")
                    || (opt.starts_with('-') && opt.len() > 1 && opt.contains('C'))
            })
    })
}

/// `NAME=...` whose NAME is spelled literally (`[A-Za-z_][A-Za-z0-9_]*`, no
/// quoting or expansion before the `=`): the shell keeps it one word that env
/// reads as an assignment, never as an option (backlog 4c9b5b32 item 34).
fn is_literal_assignment(raw: &str) -> bool {
    raw.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}
