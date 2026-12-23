//! `backlog remote asks|answer` — the HUMAN side of docs/specs/
//! remote-coordination.md (R8, §4.3, §4.4, §5 steps 2-4). It lists the asks
//! machines published to the relay, and signs + submits an answer to one of
//! them from any PC that holds the answer key.
//!
//! Transport, request signing and deadlines are the machine side's
//! (`relay::Relay`, parameterised by key path / principal / namespace
//! [`ANSWER_NS`]); the fingerprint is recomputed with the SAME
//! `remote_answer::question_fp` that `ask park` and `ask apply-signed` use,
//! and the payload comes from `remote_answer::build_payload`, the inverse of
//! the parser `apply-signed` runs, so neither side can drift.
//!
//! Fail-closed (CLAUDE.md §3): the relay is not trusted. A question whose
//! recomputed fp differs from the relay's `question_fp`, an ask that cannot
//! be parsed, a label that is not exactly one of the listed options, an
//! unreadable key or a failed `ssh-keygen` all end in a non-zero exit and
//! NOTHING is submitted. `asks` exits non-zero when any ask is marked
//! `FP MISMATCH` or unreadable.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use clap::Args;
use serde_json::{json, Value};

use super::relay::{random_hex, Relay, RelayCfg};
use super::ANSWER_NS;
use crate::ask::remote_answer::{build_payload, question_fp, AskOption};

/// Default lifetime of a signed answer (spec D8: hours to a day). Four hours:
/// long enough for the machine to sync after the human answers, short enough
/// that a leaked answer file dies the same day.
const DEFAULT_TTL_SECS: i64 = 4 * 3600;
const MAX_TTL_SECS: i64 = 24 * 3600;

/// How to reach the relay and who is asking.
#[derive(Args, Debug)]
pub struct Conn {
    /// Relay URL: https://host[:port] (via system curl) or http://host[:port]
    /// (loopback only unless --allow-insecure-http)
    #[arg(long)]
    relay: String,
    /// CA bundle to trust for an https relay (curl --cacert)
    #[arg(long)]
    relay_ca: Option<PathBuf>,
    /// Permit plain http:// to a non-loopback relay
    #[arg(long)]
    allow_insecure_http: bool,
    /// The human's private answer key (OpenSSH format)
    #[arg(long)]
    answer_key: PathBuf,
    /// Principal name the relay's allowed_signers lists for this key
    #[arg(long)]
    principal: String,
}

/// Arguments of `backlog remote answer`.
#[derive(Args, Debug)]
pub struct AnswerArgs {
    #[command(flatten)]
    conn: Conn,
    /// Machine that published the ask
    #[arg(long)]
    machine: String,
    /// Ask id
    #[arg(long)]
    ask: String,
    /// The chosen option's label, exactly as listed by `remote asks`
    #[arg(long)]
    label: String,
    /// Answer lifetime in seconds (1..=86400; default 14400 = 4h)
    #[arg(long)]
    ttl_secs: Option<i64>,
}

/// An ask as listed by the relay, with the fp recomputed locally.
struct Listed {
    machine: String,
    ask_id: String,
    question: String,
    options: Vec<AskOption>,
    local_fp: String,
    relay_fp: Option<String>,
}

impl Listed {
    fn fp_ok(&self) -> bool {
        self.relay_fp.as_deref() == Some(self.local_fp.as_str())
    }
}

fn open(c: &Conn) -> Result<Relay> {
    let cfg = RelayCfg {
        url: c.relay.clone(),
        ca: c.relay_ca.clone(),
        allow_insecure_http: c.allow_insecure_http,
    };
    Relay::with_key(
        &cfg,
        &c.principal,
        &c.answer_key,
        ANSWER_NS,
        "answer-key",
        &harness_core::remote_sig::user_remote_dir()?,
    )
}

/// Every ask the relay lists; an entry that cannot be parsed is `Err(id)` so
/// the caller can show it as unreadable instead of dropping it.
fn list(relay: &Relay) -> Result<Vec<std::result::Result<Listed, String>>> {
    let v = relay.call_tool("list_asks", json!({}))?;
    let asks = v["asks"]
        .as_array()
        .ok_or_else(|| anyhow!("relay list_asks result has no `asks` array"))?;
    Ok(asks.iter().map(parse_ask).collect())
}

fn parse_ask(a: &Value) -> std::result::Result<Listed, String> {
    let s = |k: &str| a[k].as_str().map(str::to_owned);
    let machine = s("machine").ok_or("?/?")?;
    let ask_id = s("ask_id").ok_or_else(|| format!("{machine}/?"))?;
    let id = format!("{machine}/{ask_id}");
    let question = s("question").ok_or_else(|| id.clone())?;
    let options: Vec<AskOption> = serde_json::from_value(a["options"].clone()).map_err(|_| id)?;
    let local_fp = question_fp(&question, &options);
    Ok(Listed {
        machine,
        ask_id,
        question,
        options,
        local_fp,
        relay_fp: s("question_fp"),
    })
}

pub(crate) fn asks(c: &Conn) -> Result<()> {
    let relay = open(c)?;
    let listed = list(&relay)?;
    let mut bad = 0usize;
    for l in &listed {
        match l {
            Err(id) => {
                bad += 1;
                println!("UNREADABLE ask {id}: not offered");
            }
            Ok(l) if !l.fp_ok() => {
                bad += 1;
                println!(
                    "FP MISMATCH machine={} ask={}: the relay's question_fp {} differs from the \
                     recomputed {}; not offered",
                    l.machine,
                    l.ask_id,
                    l.relay_fp.as_deref().unwrap_or("(missing)"),
                    l.local_fp
                );
            }
            Ok(l) => {
                println!("machine: {}", l.machine);
                println!("ask: {}", l.ask_id);
                println!("question: {}", l.question);
                for (i, o) in l.options.iter().enumerate() {
                    println!("  {}. {} - {}", i + 1, o.label, o.description);
                }
                println!("fp: {}", l.local_fp);
                println!();
            }
        }
    }
    if bad > 0 {
        bail!("{bad} ask(s) could not be verified (see above)");
    }
    Ok(())
}

pub(crate) fn answer(a: &AnswerArgs) -> Result<()> {
    let ttl = a.ttl_secs.unwrap_or(DEFAULT_TTL_SECS);
    if !(1..=MAX_TTL_SECS).contains(&ttl) {
        bail!("--ttl-secs {ttl} is outside 1..={MAX_TTL_SECS}");
    }
    let relay = open(&a.conn)?;
    let found = list(&relay)?
        .into_iter()
        .flatten()
        .find(|l| l.machine == a.machine && l.ask_id == a.ask)
        .ok_or_else(|| anyhow!("no readable ask {}/{} on the relay", a.machine, a.ask))?;
    if !found.fp_ok() {
        bail!(
            "fp mismatch: the relay's question_fp {} differs from the recomputed {}; refusing \
             to sign what the machine may not have asked",
            found.relay_fp.as_deref().unwrap_or("(missing)"),
            found.local_fp
        );
    }
    if !found.options.iter().any(|o| o.label == a.label) {
        bail!(
            "label {:?} is not one of the listed options ({})",
            a.label,
            found
                .options
                .iter()
                .map(|o| format!("{:?}", o.label))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let now = now_unix()?;
    let nonce = random_hex(16)?;
    let payload = build_payload(
        &found.ask_id,
        &found.local_fp,
        &a.label,
        &found.machine,
        &nonce,
        now,
        now + ttl,
    )?;
    let signature = relay.sign(payload.as_bytes())?;
    relay.call_tool(
        "submit_answer",
        json!({
            "machine": found.machine,
            "ask_id": found.ask_id,
            "answer_file": {"payload": payload, "signature": signature},
        }),
    )?;
    println!("signed and submitted:");
    println!("  machine: {}", found.machine);
    println!("  ask: {}", found.ask_id);
    println!("  answer: {}", a.label);
    println!("  fp: {}", found.local_fp);
    println!("  expires_at: {}", now + ttl);
    Ok(())
}

fn now_unix() -> Result<i64> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| anyhow!("system clock is before 1970"))?
        .as_secs();
    i64::try_from(secs).map_err(|_| anyhow!("system clock out of range"))
}
