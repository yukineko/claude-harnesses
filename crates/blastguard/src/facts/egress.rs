//! Network-egress facts (mig-c5-egress, catalog C5, spec §4).
//!
//! Types and vocabulary only. Extraction is done by the call site
//! (`detect/egress_call.rs`: the pipe-stage pairs, the body of a here-string /
//! process substitution, the `curl`/`wget` upload flags, `nc` fed a file, and the
//! `/dev/tcp` / `/dev/udp` pseudo-devices), which reports the observed shape as a
//! word. This module holds the facts and no conclusion (Deny / Ask); the
//! conclusion is `rules/egress.toml`.

/// Words that appear in `classes`. One facts record carries exactly one word.
pub mod class {
    /// A fetch/decode stage piped into an interpreter terminal.
    pub const FETCH_TO_INTERPRETER: &str = "fetch_to_interpreter";
    /// A fetch/decode stage piped into a command word that only exists at run time.
    pub const FETCH_TO_UNRESOLVED: &str = "fetch_to_unresolved";
    /// A run-time-only expansion piped into an interpreter terminal.
    pub const UNRESOLVED_TO_INTERPRETER: &str = "unresolved_to_interpreter";
    /// The body a here-string / process substitution hands an interpreter fetches
    /// or decodes remote or opaque content.
    pub const BODY_FETCH: &str = "body_fetch";
    /// `curl` / `wget` uploading a file reference to a URL.
    pub const UPLOAD: &str = "upload";
    /// `nc` / `ncat` / `netcat` reading a file on stdin.
    pub const NC_STDIN: &str = "nc_stdin";
    /// `/dev/tcp/` or `/dev/udp/` in the line.
    pub const DEV_TCP: &str = "dev_tcp";
}

/// Facts of one egress decision point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressFacts {
    /// The observed shape ([`class`]). Exactly one.
    pub classes: Vec<String>,
    /// Upstream stage text (pipe classes) or the command word (`upload`).
    /// Substituted for `{egress.up}`. Empty when the class has none.
    pub up: String,
    /// Downstream stage text (pipe classes), for `{egress.down}`. Else empty.
    pub down: String,
    /// The referenced file (`upload`, `nc_stdin`), for `{egress.target}`. Else empty.
    pub target: String,
}
