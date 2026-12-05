//! The single model-choice table (who may run as implementer / verifier /
//! skeptic, and how a verifier or skeptic tier is picked).
//!
//! Rulings consolidated here:
//!
//! - 2026-11-27 (verbatim): 「fableの使用は禁止、実装担当は今後つくるagentではsonnetにして、これはhookで強制して」
//!   — fable/mythos models are banned everywhere; implementers are sonnet.
//! - 2026-12-06: the verifier for a sonnet implementer is ALWAYS opus (a
//!   route suggestion cannot override it). Implementers are never
//!   model-escalated: only haiku -> sonnet is a ladder step; sonnet/opus/
//!   unknown hit the ceiling, and the caller replans and then asks the user.
//!   fugu clamps forbidden implementer models to sonnet. modelguard is
//!   planned to use this same matcher ([`canonical_tier`] / [`is_banned`]) so
//!   the hook and the orchestrator cannot drift apart; a later task of this
//!   run wires it (NOT yet adopted at the time of writing).
//!
//! Tier matching is word-boundary based: the model string is lowercased and
//! split on non-alphanumeric characters, and a tier is recognised only when a
//! whole token equals it (so `xopusy` or `supersonic` never collapse to a
//! tier); two different tier tokens (`claude-opus-sonnet`) are ambiguous and
//! yield `None`. The ban is the opposite, restrictive direction: fable/mythos
//! anywhere in the lowercased string (substring) is banned.
//!
//! Unknown input never maps to a permissive answer: [`Role::permits`] is
//! false for an unrecognised model and [`escalation_for_implementer`]
//! returns [`Escalation::Ceiling`].

/// Model tier, cheapest to strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Haiku,
    Sonnet,
    Opus,
}

impl Tier {
    /// The ladder, cheapest first.
    pub const LADDER: [Tier; 3] = [Tier::Haiku, Tier::Sonnet, Tier::Opus];

    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Haiku => "haiku",
            Tier::Sonnet => "sonnet",
            Tier::Opus => "opus",
        }
    }
}

/// Banned model name tokens (2026-11-27 ruling).
const BANNED: [&str; 2] = ["fable", "mythos"];

fn tokens(model: &str) -> Vec<String> {
    model
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Canonical tier of a model string, by whole-token match. `None` when no
/// token is a tier name, or when tokens name two different tiers
/// (ambiguous = undetermined, never a guess).
pub fn canonical_tier(model: &str) -> Option<Tier> {
    let toks = tokens(model);
    let mut found: Option<Tier> = None;
    for t in Tier::LADDER {
        if toks.iter().any(|tok| tok == t.as_str()) {
            if found.is_some() {
                return None;
            }
            found = Some(t);
        }
    }
    found
}

/// True when the lowercased string contains a banned name (fable/mythos)
/// anywhere. Deliberately substring-based (restrictive direction, CLAUDE.md
/// section 3), unlike tier matching.
pub fn is_banned(model: &str) -> bool {
    let m = model.to_lowercase();
    BANNED.iter().any(|b| m.contains(b))
}

/// Who a model is being chosen for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Implementer,
    Verifier,
    Skeptic,
}

impl Role {
    /// Whether `model` may serve in this role. Banned and unrecognised models
    /// are never permitted; implementers must be sonnet.
    pub fn permits(self, model: &str) -> bool {
        if is_banned(model) {
            return false;
        }
        match (self, canonical_tier(model)) {
            (_, None) => false,
            (Role::Implementer, Some(t)) => t == Tier::Sonnet,
            (_, Some(_)) => true,
        }
    }
}

/// Verifier tier for a worker. Never the worker's own tier. A sonnet worker
/// always gets opus; otherwise a non-banned, recognised, distinct suggestion
/// is honoured; otherwise haiku/opus workers get sonnet and unknown workers
/// get opus.
pub fn verifier_for(worker: &str, suggested: Option<&str>) -> Tier {
    let wt = canonical_tier(worker);
    if wt == Some(Tier::Sonnet) {
        return Tier::Opus;
    }
    let sugg = suggested.and_then(|s| {
        if is_banned(s) {
            None
        } else {
            canonical_tier(s)
        }
    });
    match sugg {
        Some(t) if Some(t) != wt => t,
        _ => match wt {
            Some(Tier::Haiku) | Some(Tier::Opus) => Tier::Sonnet,
            _ => Tier::Opus,
        },
    }
}

/// Tier of the `index`-th skeptic: round-robin over the ladder tiers other
/// than the worker's. An unrecognised worker yields opus.
pub fn skeptic_for(worker: &str, index: usize) -> Tier {
    let Some(wt) = canonical_tier(worker) else {
        return Tier::Opus;
    };
    let remaining: Vec<Tier> = Tier::LADDER.into_iter().filter(|t| *t != wt).collect();
    remaining[index % remaining.len()]
}

/// Outcome of asking for a stronger implementer model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escalation {
    To(Tier),
    /// No further model step: replan, then ask the user.
    Ceiling,
}

/// Implementer escalation (2026-12-06): only haiku -> sonnet; everything
/// else, including unknown input, is the ceiling.
pub fn escalation_for_implementer(model: &str) -> Escalation {
    match canonical_tier(model) {
        Some(Tier::Haiku) => Escalation::To(Tier::Sonnet),
        _ => Escalation::Ceiling,
    }
}
