//! interventions — intervention ledger (spec: docs/specs/interventions.md).
mod hook;
mod report;
mod store;

const MANUAL_KINDS: [&str; 9] = ["H1", "H2", "H3", "H4", "H5", "H6", "H7", "O", "D"];

fn usage() -> i32 {
    eprintln!(
        "usage: interventions hook <post-tool-use|user-prompt-submit>\n\
         \x20      interventions record --kind <H1..H7|O|D> --note <text> [--ref <id>] [--project <key>]\n\
         \x20      interventions report [--since <N>d] [--project <key>] [--json]"
    );
    64
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn cwd_project() -> String {
    match std::env::current_dir() {
        Ok(c) => store::project_of(&c),
        Err(_) => "unknown".to_string(),
    }
}

fn record_cmd(args: &[String]) -> i32 {
    let (Some(kind), Some(note)) = (flag(args, "--kind"), flag(args, "--note")) else {
        return usage();
    };
    if !MANUAL_KINDS.contains(&kind.as_str()) {
        eprintln!("interventions: invalid kind {kind:?} (expected H1..H7, O or D)");
        return 64;
    }
    // D = an AI judgment (untestable but reversible; CLAUDE.md §2). A D row without a
    // note records nothing reviewable, so it is refused rather than written.
    if kind == "D" && note.trim().is_empty() {
        eprintln!("interventions: kind D requires a non-empty --note");
        return 64;
    }
    let project = flag(args, "--project").unwrap_or_else(cwd_project);
    // O = the human's comment on a review entry; `--ref` names the entry.
    let mut detail = serde_json::json!({"note": note});
    if let Some(r) = flag(args, "--ref") {
        detail["ref"] = serde_json::json!(r);
    }
    let rec = store::record(&kind, "manual", &project, "manual", "ok", detail);
    match store::append(&rec) {
        Ok(()) => 0,
        Err(e) => {
            store::note_failure(&e);
            eprintln!("interventions: record failed: {e}");
            1
        }
    }
}

fn report_cmd(args: &[String]) -> i32 {
    let since_days = match flag(args, "--since") {
        None => 14,
        Some(s) => match s
            .strip_suffix('d')
            .and_then(|n| n.parse::<i64>().ok())
            .filter(|n| *n >= 0)
        {
            Some(n) => n,
            None => {
                eprintln!("interventions: --since expects <N>d, got {s:?}");
                return 64;
            }
        },
    };
    report::run(&report::Opts {
        since_days,
        project: flag(args, "--project"),
        json: args.iter().any(|a| a == "--json"),
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    let code = match args.first().map(String::as_str) {
        Some("hook") => match rest.first() {
            Some(ev) => {
                hook::run(ev);
                0
            }
            None => usage(),
        },
        Some("record") => record_cmd(rest),
        Some("report") => report_cmd(rest),
        _ => usage(),
    };
    std::process::exit(code);
}
