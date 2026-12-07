//! `blastguard --help` text (moved out of main.rs to keep it under the file-growth cap).

pub fn print_help() {
    println!(
        "blastguard {ver}\n\
A Claude Code PreToolUse hook that denies project-destroying operations.\n\n\
USAGE:\n  blastguard                  read a PreToolUse payload from stdin (normal mode)\n  blastguard record-approval  read a PostToolUse payload from stdin and record\n                              that this exact effect was approved\n  blastguard log [OPTIONS]    list decision/command history from violation ledger\n  blastguard --protects       print what this gate protects, from what, and why\n  blastguard --version        print version\n  blastguard --help           this help\n\n\
blastguard log lists blastguard lines from overwatch's violations.jsonl ledger:\n  blastguard log                           list all entries in file order\n  blastguard log --decision deny|ask       filter by decision (default: all)\n  blastguard log --rule <id>               filter by rule ID (default: all)\n  blastguard log --since <RFC3339|Ns|Nm|Nh|Nd>  filter by timestamp (RFC3339 only in UTC 'Z' form)\n  blastguard log --system-harm             show only system-harm lines\n  blastguard log --subagent                show only subagent lines\n  blastguard log --interactive             show only interactive lines\n  blastguard log --json                    output JSON instead of text\n\nExit codes: 0=success, 2=usage error, 3=ledger path-resolution failure, ledger\nunreadable, unparsable ledger line, or stdout write failure.\nText format prints: decision= actor= system_harm= rule= tool= cwd= then command=\n(Bash) or target= (file tools); values are escaped (\\n \\r \\t, \\xHH, \\\\) so one\nentry is one line. Absent fields print as 'unknown' (text; an absent rule prints '<absent>') or null (JSON).\n\n\
It denies recursive/wildcard rm, git reset --hard, git clean -fdx, truncate,\n\
shred, mkfs, dd of=, recursive chmod/chown, find -delete, and single-> file\n\
overwrites — while exempting repo CONFIG files (.claude/** config, *.toml,\n\
*.lock, …). A worktree checked out under .claude/worktrees/ is source, not\n\
config, and is judged by the path it would have outside that directory.",
        ver = env!("CARGO_PKG_VERSION")
    );
}
