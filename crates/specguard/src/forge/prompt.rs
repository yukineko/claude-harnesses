//! Render the normalize prompt from the template + requirement + canon pointers.
//!
//! Like specguard, the template is data: the embedded default is used unless
//! `[prompt].normalize_template` points elsewhere. The canon CONTENT is never
//! copied in — only pointers — so the agent always reads the live canon and the
//! prompt cannot drift against it (DESIGN.md §1).

use crate::parse::MARKER;

pub const DEFAULT_TEMPLATE: &str = include_str!("../../templates/normalize-prompt.md");

/// Placeholders the normalize template must contain (machine contract).
pub const NORMALIZE_PLACEHOLDERS: &[&str] = &[
    "{{PROJECT_NAME}}",
    "{{DATE}}",
    "{{MARKER}}",
    "{{SPEC_ID}}",
    "{{REQUIREMENT}}",
    "{{CANON}}",
];

/// Required placeholders missing from `template` (non-empty = contract broken).
pub fn missing_placeholders(template: &str) -> Vec<&'static str> {
    NORMALIZE_PLACEHOLDERS
        .iter()
        .filter(|p| !template.contains(**p))
        .copied()
        .collect()
}

/// Assume-mode instructions appended after the rendered template. Kept out of
/// the template itself so the template's placeholder contract and any custom
/// template are untouched.
pub const ASSUME_SECTION: &str = r#"

# 仮定モード (assume) — 上の判定の規律への追加・優先指示

決定文書に細部が書かれていない「穴」を見つけたとき、すぐ rigor: fail で止めず、次の規則で
**記録した仮定を置いて先へ進みます**。

- 元に戻せる設計判断 (後から差し替えても害が小さいもの) は、AI が決めてよい。決めた内容を
  `[[assumption]]` として必ず記録する。決め打ちを黙って requirement に混ぜない。
- 不可逆なもの・外部仕様に依存するもの (データ形式の永続化、外部との取り決め等) は、AI が決めず
  `reversible = false` かつ `blocking = true` の仮定として記録する (人間の解決を待つ印)。
- 仮定にできない矛盾 (canon 同士が食い違う等) や、requirement を1つも立てられない不足は、
  従来どおり `rigor: fail` で人間に上げる。

`[[assumption]]` は `[[requirement]]` と同じ TOML 内に書く。フィールド:

```toml
[[assumption]]
id = "A1"                # 一意
statement = "<決めた内容>"
basis = "<なぜその穴を埋めてよいと判断したか — 何が書かれていないか・何に倣ったか>"
reversible = true        # 必須 (true / false)。省略は契約違反
blocking = false         # 省略時 false。reversible = false なら true 必須
```

statement と basis は空にできません。reversible の省略、および reversible = false かつ
blocking = false はハーネスが契約違反として棄却します (draft は書かれません)。
"#;

/// Append the assume-mode section to a rendered prompt.
pub fn with_assume(rendered: &str) -> String {
    format!("{rendered}{ASSUME_SECTION}")
}

/// Render the canon-pointer block (pointers only, never content).
fn canon_block(canon: &[String]) -> String {
    if canon.is_empty() {
        return "- (canon ポインタの指定なし — プロジェクト横断の正典を参照。接地できない\n  acceptance は G1 違反として不足に上げること)\n".to_string();
    }
    canon.iter().map(|c| format!("- `{c}`\n")).collect()
}

/// Render the normalize prompt for one requirement bundle.
pub fn render(
    template: &str,
    project_name: &str,
    spec_id: &str,
    requirement: &str,
    canon: &[String],
    date: &str,
) -> String {
    template
        .replace("{{PROJECT_NAME}}", project_name)
        .replace("{{DATE}}", date)
        .replace("{{MARKER}}", MARKER)
        .replace("{{SPEC_ID}}", spec_id)
        .replace("{{CANON}}", &canon_block(canon))
        .replace("{{REQUIREMENT}}", requirement)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_template_satisfies_contract() {
        assert!(missing_placeholders(DEFAULT_TEMPLATE).is_empty());
    }

    #[test]
    fn render_fills_all_placeholders() {
        let out = render(
            DEFAULT_TEMPLATE,
            "Demo",
            "2026-01-01-login",
            "ログインを制限する",
            &["docs/auth.md#rate-limit".to_string()],
            "2026-01-01",
        );
        assert!(out.contains("Demo"));
        assert!(out.contains("2026-01-01-login"));
        assert!(out.contains("ログインを制限する"));
        assert!(out.contains("docs/auth.md#rate-limit"));
        assert!(out.contains(MARKER));
        assert!(!out.contains("{{"));
    }

    #[test]
    fn missing_placeholder_detected() {
        let m = missing_placeholders("only {{PROJECT_NAME}} here");
        assert!(m.contains(&"{{MARKER}}"));
        assert!(m.contains(&"{{REQUIREMENT}}"));
    }
}
