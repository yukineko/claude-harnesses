//! Delegated ratification (`fde ratify --delegated --verdict FILE`): the
//! pieces that are not the ratification store itself — the per-target config,
//! the verifier's verdict, the spec's `[[assumption]]` tables, the linked
//! worktree check, and the "grounds" section of the report.
//!
//! # Target config
//!
//! `<state_dir>/targets/<state_key>/target.toml`, key `ratify`:
//! `"human"` or `"delegated-reversible"`. Ruling S6 (docs/DESIGN-fde-autonomous-run.md):
//! the DEFAULT is delegated. A missing file, or a file without the `ratify`
//! key, means `delegated-reversible` ([`ConfigRead::Missing`] /
//! [`ConfigRead::KeyAbsent`]). `ratify = "human"` is human-only. An unknown
//! or mistyped value, an unparsable file and an unreadable file (IO error, a
//! directory, not UTF-8, a dangling symlink) are [`ConfigRead::Undetermined`]
//! and mean [`RatifyMode::Human`]: the restrictive answer. "Missing" and
//! "unreadable" are never folded together. Only the human writes this file;
//! the gate denies model writes into the state dir. Every other condition of a
//! delegated ratification (linked worktree, separate verifier, no open
//! findings, no blocking assumption, confinement) is unchanged.
//!
//! # Final confirmation (S6)
//!
//! A delegated target that is fully RED then GREEN (a `kind = "guard"`
//! regression guard may be complete on a PASS instead, fde-t15) is not "accepted" yet: `fde
//! report` prints `最終確認: 待ち` until the human answers `同意する` to an
//! AskUserQuestion carrying `[fde-accept:<state_key>:<spec sha256>]` (recorded
//! by `fde ask-record`, see [`crate::ask`]). Nothing in fde itself blocks a
//! merge or push before that answer: withholding them is the SKILL's
//! instruction to the agent, not a mechanism. `fde deliver` is the one
//! exception: it writes no client document before the answer. The answer is bound to
//! the registration, the ratification record, the evidence ledger and the code
//! (HEAD plus every uncommitted, non-ignored file; see `accept.rs`).
//!
//! Also: `fde ratify --delegated` is refused while a human ratification is
//! current (it never replaces it); `fde forget` leaves this config file
//! alone (an entry holding only it is "not registered"); and `fde ask-record`
//! records nothing for a payload whose `tool_input` has no `questions`.
//!
//! # Verdict
//!
//! A JSON object `{decision, author, verifier, rationale, findings}` written
//! by the verifier outside the target. See [`validate_verdict`] for what is
//! accepted; everything else is a refusal.
//!
//! # Assumptions
//!
//! The spec's `[[assumption]]` tables (`statement`, `blocking`; `basis` and
//! `reversible` optional) are read here ([`read_assumptions`]); fde's spec
//! reader elsewhere ignores them. A missing `statement` / `blocking`, a
//! mistyped field or an unparsable spec is undetermined, never "no
//! assumptions".

use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};
use serde::Deserialize;

use crate::state;

/// Config file name inside the per-target state directory.
pub const CONFIG_FILE: &str = "target.toml";
/// Verbatim copy of the accepted verdict, inside the per-target state dir.
pub const VERDICT_FILE: &str = "ratify-verdict.json";
/// The explicit human-only setting.
pub const MODE_HUMAN: &str = "human";
/// The only delegation level that exists.
pub const MODE_DELEGATED: &str = "delegated-reversible";

/// Who may ratify the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatifyMode {
    /// A human only (`ratify = "human"`; also every config that cannot be
    /// read as a valid answer).
    Human,
    /// `ratify = "delegated-reversible"`.
    DelegatedReversible,
}

/// The config path of the target with `state_key`.
pub fn config_path(state_dir: &Path, state_key: &str) -> PathBuf {
    state::target_dir(state_dir, state_key).join(CONFIG_FILE)
}

/// What the target config says, with "no answer" and "no readable answer"
/// kept apart (CLAUDE.md 3: an IO error is never folded into "missing").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigRead {
    /// There is no `target.toml` at all (not even a dangling symlink).
    Missing,
    /// The file parses as a table and has no `ratify` key.
    KeyAbsent,
    /// `ratify = "human"` or `ratify = "delegated-reversible"`.
    Set(RatifyMode),
    /// Unreadable (IO error, directory, not UTF-8), unparsable, mistyped or
    /// unknown value; the string says which.
    Undetermined(String),
}

/// Read the target config. Only a file that is absent ([`ConfigRead::Missing`])
/// or that parses and lacks the `ratify` key ([`ConfigRead::KeyAbsent`]) is
/// "no answer"; every other failure is [`ConfigRead::Undetermined`].
pub fn read_config(state_dir: &Path, state_key: &str) -> ConfigRead {
    let path = config_path(state_dir, state_key);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling symlink also reads as NotFound: that is a config
            // that exists but cannot be read, not a missing one.
            return match std::fs::symlink_metadata(&path) {
                Err(m) if m.kind() == std::io::ErrorKind::NotFound => ConfigRead::Missing,
                Err(m) => ConfigRead::Undetermined(format!("cannot stat {}: {m}", path.display())),
                Ok(_) => ConfigRead::Undetermined(format!(
                    "{} exists but cannot be read ({e})",
                    path.display()
                )),
            };
        }
        Err(e) => return ConfigRead::Undetermined(format!("cannot read {}: {e}", path.display())),
    };
    let table = match text.parse::<toml::Table>() {
        Ok(t) => t,
        Err(e) => {
            return ConfigRead::Undetermined(format!("{} is not valid TOML: {e}", path.display()))
        }
    };
    match table.get("ratify") {
        None => ConfigRead::KeyAbsent,
        Some(toml::Value::String(s)) if s == MODE_DELEGATED => {
            ConfigRead::Set(RatifyMode::DelegatedReversible)
        }
        Some(toml::Value::String(s)) if s == MODE_HUMAN => ConfigRead::Set(RatifyMode::Human),
        Some(other) => ConfigRead::Undetermined(format!(
            "{}: `ratify` must be \"{MODE_HUMAN}\" or \"{MODE_DELEGATED}\", found {other}",
            path.display()
        )),
    }
}

/// The ratify mode (ruling S6): a missing config, or one without the `ratify`
/// key, is delegated; `ratify = "human"` and every config that cannot be read
/// as a valid answer is human-only (the restrictive side).
pub fn mode(state_dir: &Path, state_key: &str) -> RatifyMode {
    match read_config(state_dir, state_key) {
        ConfigRead::Missing | ConfigRead::KeyAbsent => RatifyMode::DelegatedReversible,
        ConfigRead::Set(m) => m,
        ConfigRead::Undetermined(_) => RatifyMode::Human,
    }
}

/// One `[[assumption]]` of the spec.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Assumption {
    /// What is assumed.
    pub statement: String,
    /// Why it is assumed.
    #[serde(default)]
    pub basis: Option<String>,
    /// Whether the assumption can be undone.
    #[serde(default)]
    pub reversible: Option<bool>,
    /// Whether it blocks a delegated ratification.
    pub blocking: bool,
    /// The customer-document quote the assumption rests on (optional; shown
    /// in `fde questions`). Like the other optional fields it is not required
    /// and unknown keys stay accepted (this table never denied them).
    #[serde(default)]
    pub evidence_quote: Option<String>,
}

#[derive(Deserialize)]
struct AssumptionDoc {
    #[serde(default)]
    assumption: Vec<Assumption>,
}

/// The spec's assumptions (an empty list only when the spec has none).
/// `Undetermined` when the bytes are not UTF-8 / not TOML / an assumption is
/// malformed.
pub fn read_assumptions(spec_path: &Path, bytes: &[u8]) -> Determination<Vec<Assumption>> {
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => {
            return Determination::undetermined(format!(
                "spec {} is not UTF-8: {e}",
                spec_path.display()
            ))
        }
    };
    match toml::from_str::<AssumptionDoc>(text) {
        Ok(d) => Determination::known(d.assumption),
        Err(e) => Determination::undetermined(format!(
            "spec {} has unreadable [[assumption]] tables: {e}",
            spec_path.display()
        )),
    }
}

/// Status of one verifier finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum FindingStatus {
    /// The finding holds (needs a `resolution`).
    #[serde(rename = "CONFIRMED")]
    Confirmed,
    /// The finding was refuted (needs `refutation_evidence`).
    #[serde(rename = "REFUTED")]
    Refuted,
    /// The verifier could not trace it (needs a `resolution`).
    #[serde(rename = "UNVERIFIED")]
    Unverified,
}

impl FindingStatus {
    fn label(self) -> &'static str {
        match self {
            FindingStatus::Confirmed => "CONFIRMED",
            FindingStatus::Refuted => "REFUTED",
            FindingStatus::Unverified => "UNVERIFIED",
        }
    }
}

/// One finding of the verifier.
#[derive(Debug, Clone, Deserialize)]
pub struct Finding {
    /// Finding id.
    pub id: String,
    /// What is claimed.
    pub claim: String,
    /// Verbatim evidence for the claim.
    pub evidence_quote: String,
    /// CONFIRMED / REFUTED / UNVERIFIED.
    pub status: FindingStatus,
    /// How a CONFIRMED / UNVERIFIED finding was resolved.
    #[serde(default)]
    pub resolution: Option<String>,
    /// Why a REFUTED finding is wrong (verbatim, traced).
    #[serde(default)]
    pub refutation_evidence: Option<String>,
}

/// The verifier's verdict.
#[derive(Debug, Clone, Deserialize)]
pub struct VerdictDoc {
    /// `"ratify"` is the only decision that ratifies.
    pub decision: String,
    /// Who wrote the spec.
    pub author: String,
    /// Who verified it (must differ from `author`).
    pub verifier: String,
    /// Why the decision was taken.
    pub rationale: String,
    /// The findings; never empty.
    pub findings: Vec<Finding>,
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

fn has(s: &Option<String>) -> bool {
    s.as_deref().is_some_and(|v| !blank(v))
}

/// Parse `bytes` as a verdict. Any parse failure (missing field, wrong type,
/// unknown status, not JSON) is a refusal.
pub fn parse_verdict(bytes: &[u8]) -> Result<VerdictDoc, String> {
    serde_json::from_slice::<VerdictDoc>(bytes)
        .map_err(|e| format!("the verdict does not parse with every required field: {e}"))
}

/// The conditions a verdict must meet to ratify. `Err(why)` is a refusal.
pub fn validate_verdict(v: &VerdictDoc) -> Result<(), String> {
    if v.decision != "ratify" {
        return Err(format!(
            "the verdict decision is {:?}, not \"ratify\": a delegated ratification needs \
             decision \"ratify\" (\"ask\" and anything else go back to the human or to a \
             revised spec)",
            v.decision
        ));
    }
    if blank(&v.author) || blank(&v.verifier) {
        return Err("the verdict needs a non-empty author and verifier".to_string());
    }
    if v.author.trim().eq_ignore_ascii_case(v.verifier.trim()) {
        return Err(format!(
            "author and verifier are the same ({:?}): the verifier must be a different agent \
             from the spec's author",
            v.author
        ));
    }
    if blank(&v.rationale) {
        return Err("the verdict needs a non-empty rationale".to_string());
    }
    if v.findings.is_empty() {
        return Err(
            "the verdict lists no findings: an empty list is not evidence of a verification"
                .to_string(),
        );
    }
    for f in &v.findings {
        if blank(&f.id) || blank(&f.claim) {
            return Err("every finding needs a non-empty id and claim".to_string());
        }
        let ok = match f.status {
            FindingStatus::Confirmed | FindingStatus::Unverified => has(&f.resolution),
            FindingStatus::Refuted => has(&f.refutation_evidence),
        };
        if !ok {
            return Err(format!(
                "finding {} ({}) is unresolved: a CONFIRMED / UNVERIFIED finding needs a \
                 non-empty `resolution`, a REFUTED one a non-empty `refutation_evidence`",
                f.id,
                f.status.label()
            ));
        }
    }
    Ok(())
}

/// Whether `root` is a primary work tree that already has linked worktrees
/// (fde-t17 R1): a work tree shared with sibling worktrees must not be a
/// target, since concurrent sessions edit it.
///
/// * `Known(true)` — `.git` is a directory and `.git/worktrees/` holds at least
///   one entry (a stale, not-yet-pruned entry counts as one).
/// * `Known(false)` — `.git` is a directory with no `worktrees` directory or an
///   empty one, or `.git` is a file (a linked worktree itself).
/// * `Undetermined` — `.git` cannot be stat'ed, `.git/worktrees` cannot be read,
///   or it holds something that is not a directory (file, symlink).
pub fn has_linked_worktrees(root: &Path) -> Determination<bool> {
    let dot_git = root.join(".git");
    let meta = match std::fs::symlink_metadata(&dot_git) {
        Ok(m) => m,
        Err(e) => {
            return Determination::undetermined(format!("cannot stat {}: {e}", dot_git.display()))
        }
    };
    if !meta.is_dir() {
        return Determination::known(false);
    }
    let wt = dot_git.join("worktrees");
    let rd = match std::fs::read_dir(&wt) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Determination::known(false),
        Err(e) => return Determination::undetermined(format!("cannot read {}: {e}", wt.display())),
    };
    let mut count = 0usize;
    for entry in rd {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                return Determination::undetermined(format!("cannot read {}: {e}", wt.display()))
            }
        };
        match entry.file_type() {
            Ok(t) if t.is_dir() => count += 1,
            Ok(_) => {
                return Determination::undetermined(format!(
                    "{} is not a directory (unexpected entry under .git/worktrees)",
                    entry.path().display()
                ))
            }
            Err(e) => {
                return Determination::undetermined(format!(
                    "cannot stat {}: {e}",
                    entry.path().display()
                ))
            }
        }
    }
    Determination::known(count > 0)
}

/// The R1 refusal for `fde begin` / `fde intake`: `None` when the target may
/// be registered, else `(exit code, message)` (1 refused, 2 undetermined).
pub fn shared_primary_refusal(root: &Path) -> Option<(i32, String)> {
    match has_linked_worktrees(root) {
        Determination::Known(false) => None,
        Determination::Known(true) => Some((
            1,
            format!(
                "refused: the target {} is the primary work tree of a repo that has linked \
                 worktrees (shared with other sessions); make a linked worktree and use it as \
                 the target (`git worktree add`); nothing was registered or claimed",
                root.display()
            ),
        )),
        Determination::Undetermined(why) => Some((
            2,
            format!(
                "cannot determine whether the target {} is a shared primary work tree: {}; \
                 nothing was registered or claimed",
                root.display(),
                why.as_str()
            ),
        )),
    }
}

/// Whether the target's `.git` marks a linked worktree.
///
/// * `Known(true)` — `.git` is a file `gitdir: <D>` whose `<D>` exists, sits
///   directly under a `worktrees` directory and holds a `commondir` file.
/// * `Known(false)` — `.git` is a directory (a normal clone / main work tree).
/// * `Undetermined` — anything else (absent, garbage, a submodule pointer, a
///   dangling gitdir, an IO error).
pub fn is_linked_worktree(root: &Path) -> Determination<bool> {
    let dot_git = root.join(".git");
    let meta = match std::fs::symlink_metadata(&dot_git) {
        Ok(m) => m,
        Err(e) => {
            return Determination::undetermined(format!("cannot stat {}: {e}", dot_git.display()))
        }
    };
    if meta.is_dir() {
        return Determination::known(false);
    }
    if !meta.is_file() {
        return Determination::undetermined(format!(
            "{} is neither a file nor a directory",
            dot_git.display()
        ));
    }
    let text = match std::fs::read_to_string(&dot_git) {
        Ok(t) => t,
        Err(e) => {
            return Determination::undetermined(format!("cannot read {}: {e}", dot_git.display()))
        }
    };
    let Some(rest) = text.trim_end().strip_prefix("gitdir:") else {
        return Determination::undetermined(format!(
            "{} is not a `gitdir:` pointer",
            dot_git.display()
        ));
    };
    let gitdir = root.join(rest.trim());
    let gitdir = match gitdir.canonicalize() {
        Ok(g) => g,
        Err(e) => {
            return Determination::undetermined(format!(
                "the gitdir {} of {} cannot be resolved: {e}",
                gitdir.display(),
                dot_git.display()
            ))
        }
    };
    let under_worktrees = gitdir
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "worktrees");
    if under_worktrees && gitdir.join("commondir").is_file() {
        Determination::known(true)
    } else {
        Determination::undetermined(format!(
            "the gitdir {} is not a linked worktree's (not under `worktrees/` with a \
             `commondir`; a submodule?)",
            gitdir.display()
        ))
    }
}

/// The delegation record written into `ratification.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delegation {
    /// The delegation level used (`delegated-reversible`).
    pub delegated: String,
    /// Verifier identity.
    pub verifier: String,
    /// Author identity.
    pub author: String,
    /// Verdict decision (`ratify`).
    pub decision: String,
    /// Verdict rationale.
    pub rationale: String,
    /// Lowercase hex SHA-256 of the verdict file bytes.
    pub verdict_sha256: String,
    /// Number of `[[assumption]]` tables in the spec.
    pub assumption_count: u32,
}

/// The "grounds of ratification" section of the report, for a delegated
/// ratification. Reads the stored verdict copy, which must match the recorded
/// sha256 (a missing, altered or stale copy is `Undetermined`: the grounds
/// cannot be shown).
pub fn grounds(
    state_dir: &Path,
    state_key: &str,
    spec_path: &Path,
    spec_bytes: &[u8],
    d: &Delegation,
) -> Determination<String> {
    let path = state::target_dir(state_dir, state_key).join(VERDICT_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            return Determination::undetermined(format!(
                "delegated ratification: cannot read {}: {e}",
                path.display()
            ))
        }
    };
    let sha = crate::ratify::fingerprint(&bytes);
    if sha != d.verdict_sha256 {
        return Determination::undetermined(format!(
            "delegated ratification: {} (sha256 {sha}) is not the recorded verdict ({})",
            path.display(),
            d.verdict_sha256
        ));
    }
    let verdict = match parse_verdict(&bytes) {
        Ok(v) => v,
        Err(e) => {
            return Determination::undetermined(format!(
                "delegated ratification: stored verdict {}: {e}",
                path.display()
            ))
        }
    };
    let assumptions = match read_assumptions(spec_path, spec_bytes) {
        Determination::Known(a) => a,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut out = format!(
        "grounds of ratification: DELEGATED ({}), not a human ratification\n\
         \x20 verifier: {}\n  author: {}\n  decision: {}\n  verdict sha256: {}\n  rationale: {}\n",
        d.delegated, d.verifier, d.author, d.decision, d.verdict_sha256, d.rationale
    );
    out.push_str(&format!("assumptions ({}):\n", assumptions.len()));
    for a in &assumptions {
        let rev = a
            .reversible
            .map_or("unspecified".to_string(), |r| r.to_string());
        out.push_str(&format!(
            "  - {} (basis: {}; reversible: {rev}; blocking: {})\n",
            a.statement,
            a.basis.as_deref().unwrap_or("unspecified"),
            a.blocking
        ));
    }
    out.push_str(&format!(
        "verifier findings ({}):\n",
        verdict.findings.len()
    ));
    for f in &verdict.findings {
        out.push_str(&format!(
            "  {} [{}] {} (evidence: {})\n",
            f.id,
            f.status.label(),
            f.claim,
            f.evidence_quote
        ));
        match f.status {
            FindingStatus::Refuted => out.push_str(&format!(
                "      refutation: {}\n",
                f.refutation_evidence.as_deref().unwrap_or("")
            )),
            _ => out.push_str(&format!(
                "      resolution: {}\n",
                f.resolution.as_deref().unwrap_or("")
            )),
        }
    }
    let open: Vec<&Finding> = verdict
        .findings
        .iter()
        .filter(|f| f.status != FindingStatus::Refuted)
        .collect();
    out.push_str(&format!(
        "open items (CONFIRMED / UNVERIFIED findings, with their resolutions) ({}):\n",
        open.len()
    ));
    for f in open {
        out.push_str(&format!(
            "  {} [{}] {} -> {}\n",
            f.id,
            f.status.label(),
            f.claim,
            f.resolution.as_deref().unwrap_or("")
        ));
    }
    Determination::known(out)
}

/// Refusal helper for the ratify path.
pub fn refuse(why: impl Into<String>) -> Verdict {
    Verdict::violation(format!("refused: {}", why.into()))
}
