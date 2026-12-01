//! `$HOME` expansion of the session's recorded Bash calls (see
//! [`bash_calls_home_expanded`]).

use crate::verdict::Determination;

/// [`crate::transcript::bash_commands_by_session`] with every `$HOME` /
/// `${HOME}` the shell would expand replaced by the process's `HOME`
/// ([`crate::shellexp::expand_home`]), so `cd "$HOME/repo" && …` names a
/// literal directory. A command `expand_home` refuses (a forbidden expansion,
/// a rebinding of `HOME`, an unusable `HOME`) and every command when `HOME`
/// is unset is kept verbatim: it is then judged exactly as before, i.e. a
/// `$`-word stays non-literal and the call unattributable (CLAUDE.md 3).
pub(super) fn bash_calls_home_expanded(
    path: &str,
) -> Determination<Vec<crate::transcript::BashCall>> {
    let calls = match crate::transcript::bash_commands_by_session(path) {
        Determination::Known(v) => v,
        Determination::Undetermined(why) => {
            return Determination::undetermined(why.as_str().to_string())
        }
    };
    let home = std::env::var("HOME").ok();
    Determination::known(
        calls
            .into_iter()
            .map(|mut c| {
                if let Some(e) = home
                    .as_deref()
                    .and_then(|h| crate::shellexp::expand_home(&c.command, h))
                {
                    c.command = e;
                }
                c
            })
            .collect(),
    )
}
