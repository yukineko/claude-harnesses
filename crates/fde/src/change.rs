//! Requirement fingerprints and the carry-over plan of a re-ratification
//! (spec fde-change, human decision A3: 「失敗の記録だけ引き継ぐ」).
//!
//! * A requirement fingerprint is the SHA-256 of the whole parsed table of the
//!   requirement (every key it has; strings by value, so comments, blank
//!   lines and key order do not count), the `[spec] id`, and the tables of the
//!   assumptions it depends on: those listed in its optional `assumptions`
//!   field, or all of them when the field is absent (fail closed).
//! * When changed spec bytes are re-ratified and at least one requirement is
//!   changed, added or removed, the RED records of the *unchanged*
//!   requirements are carried over (by ledger position); their GREENs are not.
//! * Anything that cannot be decided makes the requirement *changed*: nothing
//!   of it is carried over. The ledger is never rewritten.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sha2::{Digest, Sha256};

/// One requirement's fingerprint in `ratification.json`. `fingerprint` is
/// optional on read so that a damaged entry is *seen* (and read as "cannot
/// decide") instead of failing the whole file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReqFp {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// A RED record of the ledger carried over into the current ratification:
/// the ledger position, the requirement, and the ratification
/// (`fingerprint`, `ratified_head`) it was recorded under.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CarriedRec {
    pub index: usize,
    pub req: String,
    pub fingerprint: String,
    pub ratified_head: String,
}

/// A requirement whose carry-over could not be decided, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Undecided {
    pub req: String,
    pub why: String,
}

/// What changed against the previous ratification (for `fde report`).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeNote {
    /// Whole-spec fingerprint of the previous ratification.
    pub from_fingerprint: String,
    pub changed: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub undecided: Vec<Undecided>,
}

/// The previous ratification as far as the plan reads it.
pub enum Old {
    /// There was none (first ratification, `fde begin` ran again, forgotten).
    Absent,
    /// It exists but cannot be read.
    Unreadable(String),
    Present(OldRat),
}

/// Read the previous `ratification.json` for the plan only: just the fields
/// the plan needs (`fingerprint`, `head`, `requirements`, `carried`,
/// `change`) are taken from the JSON, so damage elsewhere in the file (say its
/// `asked` part) does not hide them. A missing file is [`Old::Absent`]; bytes
/// that are not JSON, or without a string `fingerprint`, are unreadable
/// (everything is then "cannot decide"). A damaged `requirements` reads as
/// absent (cannot decide), a damaged `carried` / `change` as empty.
pub fn read_old(path: &Path) -> Old {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Old::Absent,
        Err(e) => return Old::Unreadable(format!("{}: {e}", path.display())),
    };
    let v: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => return Old::Unreadable(format!("{} is not valid JSON: {e}", path.display())),
    };
    let Some(fingerprint) = v
        .get("fingerprint")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
    else {
        return Old::Unreadable(format!("{} has no fingerprint", path.display()));
    };
    let get = |k: &str| v.get(k).cloned();
    Old::Present(OldRat {
        fingerprint,
        head: v
            .get("head")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        requirements: get("requirements").and_then(|x| serde_json::from_value(x).ok()),
        carried: get("carried")
            .and_then(|x| serde_json::from_value(x).ok())
            .unwrap_or_default(),
        note: get("change").and_then(|x| serde_json::from_value(x).ok()),
    })
}

pub struct OldRat {
    pub fingerprint: String,
    pub head: Option<String>,
    pub requirements: Option<Vec<ReqFp>>,
    pub carried: Vec<CarriedRec>,
    pub note: Option<ChangeNote>,
}

/// What the new ratification records, and what `fde ratify` states.
#[derive(Debug, Default)]
pub struct Plan {
    pub requirements: Option<Vec<ReqFp>>,
    pub carried: Vec<CarriedRec>,
    pub note: Option<ChangeNote>,
    lines: Vec<String>,
    /// Per-requirement lines of an all-unchanged re-ratification (only the
    /// bytes changed). Stated only for `--by-ask` / `--delegated`
    /// ([`Plan::announce`] with `explicit`).
    same_lines: Vec<String>,
    /// How many records the previous ratification's epoch held.
    prior: Prior,
}

/// What the previous ratification's evidence epoch held.
#[derive(Debug, Default)]
pub enum Prior {
    /// There was no previous ratification.
    #[default]
    None,
    Count(usize),
    /// Cannot be counted (reason). Never read as "nothing to lose".
    Unknown(String),
}

impl Plan {
    /// State the classification on stdout. Call only after the ratification
    /// that holds `carried` was written. With `explicit` (`fde ratify
    /// --by-ask` / `--delegated`) a re-ratification that changes no
    /// requirement also states each requirement, and one that leaves no record
    /// of the previous epoch counting prints a `fde: warning:` line with the
    /// count and the reason. Plain `fde ratify` keeps its older output.
    pub fn announce(&self, explicit: bool) {
        for l in &self.lines {
            println!("{l}");
        }
        if !explicit {
            return;
        }
        for l in &self.same_lines {
            println!("{l}");
        }
        if !self.carried.is_empty() {
            return;
        }
        match &self.prior {
            Prior::None | Prior::Count(0) => {}
            Prior::Count(n) => println!(
                "fde: warning: all {n} evidence record(s) of the previous ratification no longer \
                 count and none is carried over (only RED records of unchanged requirements \
                 are, and only when a requirement changed); record the evidence again"
            ),
            Prior::Unknown(why) => println!(
                "fde: warning: whether evidence of the previous ratification is lost cannot be \
                 determined ({why}); none is carried over"
            ),
        }
    }
}

/// Why a requirement has no fingerprint: it is *changed* for sure (a listed
/// assumption that does not exist), or it *cannot be decided*.
#[derive(Debug, Clone)]
pub enum NoFp {
    Changed(String),
    Undecided(String),
}

type Fps = Vec<(String, Result<String, NoFp>)>;

fn canon(v: &toml::Value, out: &mut String) {
    match v {
        toml::Value::String(s) => out.push_str(&format!("s{s:?}")),
        toml::Value::Integer(i) => out.push_str(&format!("i{i}")),
        toml::Value::Float(f) => out.push_str(&format!("f{:?}", f.to_bits())),
        toml::Value::Boolean(b) => out.push_str(&format!("b{b}")),
        toml::Value::Datetime(d) => out.push_str(&format!("d{d}")),
        toml::Value::Array(a) => {
            out.push('[');
            for x in a {
                canon(x, out);
                out.push(',');
            }
            out.push(']');
        }
        toml::Value::Table(t) => {
            let mut keys: Vec<&String> = t.keys().collect();
            keys.sort();
            out.push('{');
            for k in keys {
                out.push_str(&format!("{k:?}:"));
                if let Some(x) = t.get(k) {
                    canon(x, out);
                }
                out.push(',');
            }
            out.push('}');
        }
    }
}

fn canon_of(v: &toml::Value) -> String {
    let mut s = String::new();
    canon(v, &mut s);
    s
}

fn hex(bytes: &[u8]) -> String {
    let mut h = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        h.push_str(&format!("{b:02x}"));
    }
    h
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The requirement fingerprints of the spec `bytes`, in spec order. The outer
/// `Err` means the spec as a whole cannot be read; an inner `Err` is one
/// requirement that cannot be fingerprinted.
pub fn fingerprints(bytes: &[u8]) -> Result<Fps, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("the spec is not UTF-8: {e}"))?;
    let doc: toml::Value =
        toml::from_str(text).map_err(|e| format!("the spec is not readable TOML: {e}"))?;
    let spec_id = doc
        .get("spec")
        .and_then(|s| s.get("id"))
        .and_then(toml::Value::as_str)
        .ok_or("the spec has no [spec] id")?;
    let mut assumptions: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(a) = doc.get("assumption") {
        let arr = a
            .as_array()
            .ok_or("`assumption` is not an array of tables")?;
        for t in arr {
            let id = t
                .get("id")
                .and_then(toml::Value::as_str)
                .ok_or("an [[assumption]] has no string id")?;
            assumptions
                .entry(id.to_string())
                .or_default()
                .push(canon_of(t));
        }
    }
    let reqs = match doc.get("requirement") {
        None => return Ok(Vec::new()),
        Some(r) => r
            .as_array()
            .ok_or("`requirement` is not an array of tables")?,
    };
    let mut seen = BTreeSet::new();
    let mut out: Fps = Vec::new();
    for r in reqs {
        let id = r
            .get("id")
            .and_then(toml::Value::as_str)
            .ok_or("a [[requirement]] has no string id")?;
        if !seen.insert(id.to_string()) {
            return Err(format!("requirement {id} appears more than once"));
        }
        out.push((id.to_string(), one(spec_id, r, &assumptions)));
    }
    Ok(out)
}

fn one(
    spec_id: &str,
    req: &toml::Value,
    assumptions: &BTreeMap<String, Vec<String>>,
) -> Result<String, NoFp> {
    let mut deps: Vec<&String> = Vec::new();
    let mut all = false;
    match req.get("assumptions") {
        None => all = true,
        Some(l) => {
            let bad =
                || NoFp::Undecided("its `assumptions` is not an array of strings".to_string());
            let arr = l.as_array().ok_or_else(bad)?;
            for x in arr {
                let id = x.as_str().ok_or_else(bad)?;
                let (k, _) = assumptions.get_key_value(id).ok_or_else(|| {
                    NoFp::Changed(format!(
                        "it lists assumption {id}, which the spec does not have"
                    ))
                })?;
                deps.push(k);
            }
        }
    }
    let mut s = format!("fde-req-fp-1\0{spec_id:?}\0{}\0", canon_of(req));
    if all {
        for tables in assumptions.values() {
            for t in tables {
                s.push_str(t);
                s.push('\0');
            }
        }
    } else {
        deps.sort();
        deps.dedup();
        for k in deps {
            if let Some(tables) = assumptions.get(k) {
                for t in tables {
                    s.push_str(t);
                    s.push('\0');
                }
            }
        }
    }
    Ok(hex(s.as_bytes()))
}

enum Class {
    /// Same fingerprint (a candidate for carrying).
    Same,
    Changed(Option<String>),
    Added,
    Undecided(String),
}

/// Decide the carry-over of a ratification of spec `bytes` (fingerprint
/// `new_fp`, taken at `new_head`) against the previous one. Never fails: what
/// cannot be decided is *changed*.
pub fn plan(
    old: &Old,
    bytes: &[u8],
    new_fp: &str,
    new_head: &str,
    ledger: &Path,
    root: &Path,
) -> Plan {
    let mut p = plan_inner(old, bytes, new_fp, new_head, ledger, root);
    p.prior = match old {
        Old::Absent => Prior::None,
        Old::Unreadable(why) => Prior::Unknown(why.clone()),
        Old::Present(o) => match &o.head {
            None => Prior::Unknown("the previous ratification has no recorded HEAD".to_string()),
            Some(h) => {
                match crate::evidence::epoch_record_count(ledger, &o.fingerprint, h, &o.carried) {
                    Ok(n) => Prior::Count(n),
                    Err(why) => Prior::Unknown(why),
                }
            }
        },
    };
    p
}

fn plan_inner(
    old: &Old,
    bytes: &[u8],
    new_fp: &str,
    new_head: &str,
    ledger: &Path,
    root: &Path,
) -> Plan {
    let new = fingerprints(bytes);
    let requirements = new.as_ref().ok().map(|f| {
        f.iter()
            .map(|(id, r)| ReqFp {
                id: id.clone(),
                fingerprint: r.as_ref().ok().cloned(),
            })
            .collect::<Vec<_>>()
    });
    let mut plan = Plan {
        requirements,
        ..Plan::default()
    };
    let o = match old {
        Old::Absent => return plan,
        Old::Present(o) => o,
        Old::Unreadable(why) => {
            let why = format!("the previous ratification cannot be read: {why}");
            return undecided_all(plan, new.as_ref().ok(), None, &why, "");
        }
    };
    if o.fingerprint == new_fp {
        // Same bytes: the epoch (and what was carried into it) is kept at the
        // same HEAD; at another HEAD everything is discarded.
        if o.head.as_deref() == Some(new_head) {
            plan.carried = o.carried.clone();
            plan.note = o.note.clone();
        }
        return plan;
    }
    let fps = match &new {
        Ok(f) => f,
        Err(why) => {
            let why = format!("the new spec cannot be read: {why}");
            return undecided_all(plan, None, o.requirements.as_ref(), &why, &o.fingerprint);
        }
    };
    let Some(old_list) = &o.requirements else {
        let why = "the previous ratification has no requirement fingerprints";
        return undecided_all(plan, Some(fps), None, why, &o.fingerprint);
    };
    let mut classes: Vec<(String, Class)> = Vec::new();
    for (id, r) in fps {
        let c = match old_list.iter().find(|e| e.id == *id) {
            None => Class::Added,
            Some(e) => match (&e.fingerprint, r) {
                (_, Err(NoFp::Changed(why))) => Class::Changed(Some(why.clone())),
                (_, Err(NoFp::Undecided(why))) => Class::Undecided(why.clone()),
                (Some(f), Ok(n)) if is_hex64(f) => {
                    if f == n {
                        Class::Same
                    } else {
                        Class::Changed(None)
                    }
                }
                _ => Class::Undecided(
                    "the previous requirement fingerprint is missing or not 64 lowercase hex"
                        .to_string(),
                ),
            },
        };
        classes.push((id.clone(), c));
    }
    let removed: Vec<String> = old_list
        .iter()
        .filter(|e| !fps.iter().any(|(id, _)| *id == e.id))
        .map(|e| e.id.clone())
        .collect();
    let all_same = removed.is_empty() && classes.iter().all(|(_, c)| matches!(c, Class::Same));
    if all_same {
        // Only comments, blank lines or order changed: the same spec again.
        // Nothing is carried (the evidence is discarded as for the same spec);
        // `--by-ask` / `--delegated` still state each requirement.
        plan.same_lines = classes
            .iter()
            .map(|(id, _)| {
                format!(
                    "{id}: unchanged (carried over): 0 RED record(s); an all-unchanged \
                     re-ratification carries no record"
                )
            })
            .collect();
        return plan;
    }
    let same: BTreeSet<String> = classes
        .iter()
        .filter(|(_, c)| matches!(c, Class::Same))
        .map(|(id, _)| id.clone())
        .collect();
    let picked = match &o.head {
        None => Err("the previous ratification has no recorded HEAD".to_string()),
        Some(h) => crate::evidence::carry_select(
            ledger,
            &o.fingerprint,
            h,
            &o.carried,
            &same,
            new_head,
            root,
        ),
    };
    let mut note = ChangeNote {
        from_fingerprint: o.fingerprint.clone(),
        ..ChangeNote::default()
    };
    let mut lines = Vec::new();
    let mut carried = Vec::new();
    for (id, c) in &classes {
        match c {
            Class::Added => {
                lines.push(format!("{id}: added"));
                note.added.push(id.clone());
            }
            Class::Changed(why) => {
                match why {
                    Some(w) => lines.push(format!("{id}: changed ({w})")),
                    None => lines.push(format!("{id}: changed")),
                }
                note.changed.push(id.clone());
            }
            Class::Undecided(why) => {
                lines.push(format!("{id}: changed (cannot decide: {why})"));
                note.undecided.push(Undecided {
                    req: id.clone(),
                    why: why.clone(),
                });
            }
            Class::Same => match &picked {
                Err(why) => {
                    lines.push(format!("{id}: changed (cannot decide: {why})"));
                    note.undecided.push(Undecided {
                        req: id.clone(),
                        why: why.clone(),
                    });
                }
                Ok(p) => match p.get(id) {
                    Some(Ok(sel)) if !sel.recs.is_empty() => {
                        lines.push(format!(
                            "{id}: unchanged (carried over): {} RED record(s)",
                            sel.recs.len()
                        ));
                        carried.extend(sel.recs.iter().cloned());
                    }
                    Some(Ok(sel)) if sel.rejected > 0 => {
                        let why = "no RED of it lies on the ratified history between the previous \
                                   and the new ratification";
                        lines.push(format!("{id}: changed (cannot decide: {why})"));
                        note.undecided.push(Undecided {
                            req: id.clone(),
                            why: why.to_string(),
                        });
                    }
                    Some(Ok(_)) => {
                        lines.push(format!("{id}: unchanged, no RED record to take over"));
                    }
                    Some(Err(why)) => {
                        lines.push(format!("{id}: changed (cannot decide: {why})"));
                        note.undecided.push(Undecided {
                            req: id.clone(),
                            why: why.clone(),
                        });
                    }
                    None => {
                        let why = "the carry-over of it was not computed";
                        lines.push(format!("{id}: changed (cannot decide: {why})"));
                        note.undecided.push(Undecided {
                            req: id.clone(),
                            why: why.to_string(),
                        });
                    }
                },
            },
        }
    }
    for id in &removed {
        lines.push(format!("{id}: removed"));
        note.removed.push(id.clone());
    }
    plan.carried = carried;
    plan.note = Some(note);
    plan.lines = lines;
    plan
}

/// Nothing is carried: every requirement is `changed (cannot decide: why)`.
/// The ids come from the new spec when it reads, else from the previous
/// ratification's list, else a single line without an id.
fn undecided_all(
    mut plan: Plan,
    new: Option<&Fps>,
    old_list: Option<&Vec<ReqFp>>,
    why: &str,
    from: &str,
) -> Plan {
    let ids: Vec<String> = match (new, old_list) {
        (Some(f), _) => f.iter().map(|(id, _)| id.clone()).collect(),
        (None, Some(l)) => l.iter().map(|e| e.id.clone()).collect(),
        (None, None) => Vec::new(),
    };
    let mut note = ChangeNote {
        from_fingerprint: from.to_string(),
        ..ChangeNote::default()
    };
    if ids.is_empty() {
        plan.lines
            .push(format!("all requirements: changed (cannot decide: {why})"));
        note.undecided.push(Undecided {
            req: "*".to_string(),
            why: why.to_string(),
        });
    }
    for id in ids {
        plan.lines
            .push(format!("{id}: changed (cannot decide: {why})"));
        note.undecided.push(Undecided {
            req: id,
            why: why.to_string(),
        });
    }
    plan.note = Some(note);
    plan
}
