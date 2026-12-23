//! want 23f5cf38 (user ruling 2026-12-23, verbatim 「TOMLを正本とする」):
//! `.compass/goal.toml` is the canonical statement of the goal and
//! `.compass/charter.md` is generated from it.
//!
//! Contract pinned here:
//! - `compass goal render [--root DIR] [--write]`: deterministic charter.md from
//!   goal.toml. No goal.toml => exit 1. Unparseable / missing `north_star` or a
//!   dod `id`/`text` / duplicate dod id => exit 2.
//! - `compass goal check [--root DIR]`: charter.md byte-equal to the render => 0,
//!   different (or missing) => 1, no goal.toml => 0, cannot determine => 2.
//!
//! Every failure case also asserts what stderr names: clap itself exits 2 for an
//! unknown subcommand, so an exit code alone would pass without any `goal`
//! command at all.

use std::path::Path;
use std::process::{Command, Stdio};

const GOAL: &str = r###"north_star = """
【目的と手段】
- 「かえるものをつくる」— 最上位の目的。
- 手段: coding engine を作る。

顧客に納品できる道具にする。"""
next_action = """
作業リストは wants-list（`backlog want list`）に置く。
p0/p1 issue → wants-list → p2 issue"""

[[dod]]
id = "DoD-C1"
text = "（外向き・主）: 模擬顧客案件 1 件を fde で A1→A4 まで通す。"

[[dod]]
id = "DoD-C2"
text = "（外向き・主）: B4 と B2 が \"Deny\" を返す（path \\ tmp）。"

[[dod]]
id = "DoD-C3"
text = "（外向き・主）: (user, repo) スコープが決定論的に解決される（§3）。"

[measuring_stick]
primary = "顧客に納品できる状態への接近距離 ÷ コスト。"

[[current_gap]]
text = """
【2026-12-11 — 外向きの gap】
- DoD-C1〜C3 の確定数は 2。
- 模擬顧客案件はまだ選んでいない。"""

[[current_gap]]
text = "経済性（人間介入回数）は未測定。"

[[parked]]
text = "SES 市場の前提は 2027-03 に測り直す。"
"###;

const MINIMAL: &str = "north_star = \"N\"\n\n[[dod]]\nid = \"DoD-1\"\ntext = \"t\"\n";

struct Fx {
    tmp: tempfile::TempDir,
}

impl Fx {
    fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("proj/.compass")).unwrap();
        std::fs::create_dir_all(tmp.path().join("home")).unwrap();
        Fx { tmp }
    }

    fn with_goal(goal: &str) -> Self {
        let f = Self::empty();
        std::fs::write(f.goal(), goal).unwrap();
        f
    }

    fn root(&self) -> std::path::PathBuf {
        self.tmp.path().join("proj")
    }

    fn goal(&self) -> std::path::PathBuf {
        self.root().join(".compass/goal.toml")
    }

    fn charter(&self) -> std::path::PathBuf {
        self.root().join(".compass/charter.md")
    }

    fn run_in(&self, cwd: &Path, args: &[&str]) -> (i32, Vec<u8>, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_compass"))
            .args(args)
            .current_dir(cwd)
            .env("HOME", self.tmp.path().join("home"))
            .env_remove("CLAUDE_PROJECT_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            out.stdout,
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// `compass goal <args> --root <proj>`, run from outside the project.
    fn goal_cmd(&self, args: &[&str]) -> (i32, Vec<u8>, String) {
        let root = self.root();
        let mut all = vec!["goal"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--root", root.to_str().unwrap()]);
        self.run_in(self.tmp.path(), &all)
    }

    fn render(&self) -> String {
        let (code, out, err) = self.goal_cmd(&["render"]);
        assert_eq!(code, 0, "render must succeed: {err}");
        String::from_utf8(out).unwrap()
    }
}

/// Body of the `## <name>` section.
fn section<'a>(md: &'a str, name: &str) -> &'a str {
    let head = format!("## {name}\n");
    let start = md
        .find(&head)
        .unwrap_or_else(|| panic!("no `## {name}` heading in:\n{md}"))
        + head.len();
    let rest = &md[start..];
    &rest[..rest.find("\n## ").unwrap_or(rest.len())]
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal render` does not exist"]
fn render_carries_every_field_into_its_section() {
    let f = Fx::with_goal(GOAL);
    let md = f.render();

    let north = section(&md, "north_star");
    assert!(north.contains(
        "【目的と手段】\n- 「かえるものをつくる」— 最上位の目的。\n- 手段: coding engine を作る。\n\n顧客に納品できる道具にする。"
    ), "{north}");

    let dod = section(&md, "definition_of_done");
    let bullets: Vec<&str> = dod.lines().filter(|l| l.starts_with("- ")).collect();
    assert_eq!(bullets.len(), 3, "one bullet per [[dod]]: {dod}");
    for (bullet, (id, text)) in bullets.iter().zip([
        (
            "DoD-C1",
            "（外向き・主）: 模擬顧客案件 1 件を fde で A1→A4 まで通す。",
        ),
        (
            "DoD-C2",
            "（外向き・主）: B4 と B2 が \"Deny\" を返す（path \\ tmp）。",
        ),
        (
            "DoD-C3",
            "（外向き・主）: (user, repo) スコープが決定論的に解決される（§3）。",
        ),
    ]) {
        assert!(bullet.starts_with(&format!("- {id}")), "{bullet}");
        assert!(bullet.contains(text), "{bullet}");
    }

    assert!(section(&md, "measuring_stick").contains("顧客に納品できる状態への接近距離 ÷ コスト。"));

    let gap = section(&md, "current_gap");
    let first = gap
        .find("【2026-12-11 — 外向きの gap】\n- DoD-C1〜C3 の確定数は 2。\n- 模擬顧客案件はまだ選んでいない。")
        .unwrap_or_else(|| panic!("first gap: {gap}"));
    let second = gap
        .find("経済性（人間介入回数）は未測定。")
        .unwrap_or_else(|| panic!("second gap: {gap}"));
    assert!(first < second, "gap order preserved: {gap}");

    assert!(section(&md, "next_action").contains(
        "作業リストは wants-list（`backlog want list`）に置く。\np0/p1 issue → wants-list → p2 issue"
    ));
    assert!(section(&md, "parked").contains("SES 市場の前提は 2027-03 に測り直す。"));
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal render` does not exist"]
fn render_is_deterministic_and_does_not_write() {
    let f = Fx::with_goal(GOAL);
    std::fs::write(f.charter(), "hand written\n").unwrap();
    let first = f.render();
    let second = f.render();
    assert_eq!(first, second);
    assert_eq!(
        std::fs::read_to_string(f.charter()).unwrap(),
        "hand written\n",
        "render without --write must not touch charter.md"
    );
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal render` does not exist"]
fn optional_sections_may_be_omitted() {
    let f = Fx::with_goal(MINIMAL);
    let md = f.render();
    assert!(section(&md, "north_star").contains('N'));
    assert!(section(&md, "definition_of_done").contains("- DoD-1"));
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal render` does not exist"]
fn render_defaults_root_to_the_current_directory() {
    let f = Fx::with_goal(GOAL);
    let (code, out, err) = f.run_in(&f.root(), &["goal", "render"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(String::from_utf8(out).unwrap(), f.render());
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal render --write` does not exist"]
fn render_write_writes_exactly_the_rendered_bytes() {
    let f = Fx::with_goal(GOAL);
    let expected = f.render();
    std::fs::write(f.charter(), "stale\n").unwrap();
    let (code, _out, err) = f.goal_cmd(&["render", "--write"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(std::fs::read(f.charter()).unwrap(), expected.into_bytes());
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal render` does not exist"]
fn render_without_goal_toml_exits_1() {
    let f = Fx::empty();
    std::fs::write(f.charter(), "keep\n").unwrap();
    for args in [&["render"][..], &["render", "--write"][..]] {
        let (code, _out, err) = f.goal_cmd(args);
        assert_eq!(code, 1, "{args:?}: {err}");
        assert!(err.contains("goal.toml"), "{args:?}: {err}");
    }
    assert_eq!(std::fs::read_to_string(f.charter()).unwrap(), "keep\n");
}

/// Broken goal.toml: exit 2 from render, render --write and check; charter.md
/// is left alone.
fn assert_broken(goal: &str, names: &str) {
    let f = Fx::with_goal(goal);
    std::fs::write(f.charter(), "keep\n").unwrap();
    for args in [&["render"][..], &["render", "--write"][..], &["check"][..]] {
        let (code, _out, err) = f.goal_cmd(args);
        assert_eq!(code, 2, "{args:?} on {goal:?}: {err}");
        assert!(err.contains(names), "{args:?} must name {names}: {err}");
    }
    assert_eq!(std::fs::read_to_string(f.charter()).unwrap(), "keep\n");
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal` does not exist"]
fn unparseable_goal_toml_exits_2() {
    assert_broken("north_star = \"unterminated\n[[dod]\n", "goal.toml");
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal` does not exist"]
fn missing_required_keys_exit_2() {
    for goal in [
        "[[dod]]\nid = \"DoD-1\"\ntext = \"t\"\n",
        "north_star = \"N\"\n\n[[dod]]\ntext = \"t\"\n",
        "north_star = \"N\"\n\n[[dod]]\nid = \"DoD-1\"\n",
    ] {
        assert_broken(goal, "goal.toml");
    }
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal` does not exist"]
fn duplicate_dod_id_exits_2() {
    assert_broken(
        "north_star = \"N\"\n\n[[dod]]\nid = \"DoD-C1\"\ntext = \"a\"\n\n[[dod]]\nid = \"DoD-C1\"\ntext = \"b\"\n",
        "DoD-C1",
    );
}

#[test]
#[ignore = "RED(23f5cf38): an unreadable goal.toml must not read as absent"]
fn goal_toml_that_cannot_be_read_is_not_absent() {
    let f = Fx::empty();
    std::fs::create_dir(f.goal()).unwrap();
    for args in [&["render"][..], &["check"][..]] {
        let (code, _out, err) = f.goal_cmd(args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(err.contains("goal.toml"), "{args:?}: {err}");
    }
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal check` does not exist"]
fn check_matching_charter_exits_0() {
    let f = Fx::with_goal(GOAL);
    std::fs::write(f.charter(), f.render()).unwrap();
    let (code, _out, err) = f.goal_cmd(&["check"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal check` does not exist"]
fn check_any_byte_difference_exits_1() {
    let f = Fx::with_goal(GOAL);
    let good = f.render();
    for bad in [
        format!("{good}\n"),
        good.replace("接近距離", "距離"),
        String::new(),
    ] {
        std::fs::write(f.charter(), &bad).unwrap();
        let (code, _out, err) = f.goal_cmd(&["check"]);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("charter.md"), "{err}");
        assert_eq!(
            std::fs::read_to_string(f.charter()).unwrap(),
            bad,
            "check must not repair"
        );
    }
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal check` does not exist"]
fn check_missing_charter_exits_1() {
    let f = Fx::with_goal(GOAL);
    let (code, _out, err) = f.goal_cmd(&["check"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("charter.md"), "{err}");
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal check` does not exist"]
fn check_without_goal_toml_exits_0() {
    let f = Fx::empty();
    std::fs::write(f.charter(), "hand written\n").unwrap();
    let (code, _out, err) = f.goal_cmd(&["check"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
#[ignore = "RED(23f5cf38): `compass goal check` does not exist"]
fn check_unreadable_charter_exits_2() {
    let f = Fx::with_goal(GOAL);
    std::fs::create_dir(f.charter()).unwrap();
    let (code, _out, err) = f.goal_cmd(&["check"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("charter.md"), "{err}");
}
