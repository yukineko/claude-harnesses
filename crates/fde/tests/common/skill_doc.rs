// Shared by doc-prose tests: `skills/fde/SKILL.md` keeps a pointer to each moved
// section (`<!-- fde-skill-ref: references/X -->` + one pointer line + blank line)
// and the section text lives verbatim in `skills/fde/references/X`. `expand`
// puts each referenced file back at its pointer so a test sees the whole skill
// in its original section order.
#![allow(dead_code)]

const MARK: &str = "<!-- fde-skill-ref: ";

pub fn expand(skill_text: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/fde");
    let lines: Vec<&str> = skill_text.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        if let Some(rest) = l.strip_prefix(MARK) {
            let rel = rest.trim_end_matches("-->").trim();
            let p = dir.join(rel);
            let body = std::fs::read_to_string(&p)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()));
            out.push(body.trim_end_matches('\n').to_string());
            out.push(String::new());
            i += 3; // marker, pointer line, blank
            continue;
        }
        out.push(l.to_string());
        i += 1;
    }
    out.join("\n")
}
