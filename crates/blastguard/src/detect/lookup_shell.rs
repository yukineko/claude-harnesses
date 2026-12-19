//! Command-lookup changes on the line (backlog 4edcc9cf).
//!
//! `cat <<'EOF'` feeds data to `cat`; `bash <<'EOF'` feeds a PROGRAM to a shell, and the line is
//! judged as that program typed (`embedded_shell`). A line can change what a command word looks
//! up before it is called: `alias cat=bash`, `hash -p /bin/bash cat`. The word that is called afterwards may then be a shell, so the code it is fed is
//! judged by the stricter reading: as the program a shell would read
//! (docs/specs/blastguard-policy.md section 0, "what runs is not determined").
//!
//! This only widens what counts as a shell reader of a heredoc / here-string / `echo LIT |`
//! body; a line that changes the lookup and feeds nobody is not touched (`export PATH=/x` alone
//! stays Allow).

use super::ast::{SimpleCommand, Value, Word};

/// The command words a line may have re-pointed at a shell.
#[derive(Debug, Default, Clone)]
pub(super) struct Lookup {
    /// Names a lookup change maps (`alias NAME=`, `hash -p P NAME`).
    names: Vec<String>,
    /// A mapping whose name the text does not give (`alias $X=...`): any word may be the shell.
    all: bool,
}

fn lit(w: &Word) -> Option<&str> {
    match &w.value {
        Value::Literal(s) => Some(s.as_str()),
        _ => None,
    }
}

fn base(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

impl Lookup {
    /// What the commands of one line map to a shell by name: `alias NAME=...` and
    /// `hash -p PATH NAME` (the callers add the functions whose body runs a shell). A change of
    /// `PATH`, `enable -n` and `shopt -s expand_aliases` name no shell, so they re-point no command
    /// (backlog d7101a29: `export PATH=/opt/bin:$PATH; git commit -F - <<'EOF'` is a commit).
    pub(super) fn read(commands: &[SimpleCommand]) -> Self {
        let mut l = Lookup::default();
        for c in commands {
            let Some(head) = c.argv.first().and_then(lit) else {
                continue;
            };
            let args = &c.argv[1..];
            match base(head) {
                "alias" => {
                    for a in args {
                        match lit(a) {
                            Some(s) if s.starts_with('-') => {}
                            Some(s) => {
                                if let Some((n, _)) = s.split_once('=') {
                                    l.names.push(n.to_string());
                                }
                            }
                            None => l.all = true,
                        }
                    }
                }
                "hash" if args.iter().any(|a| lit(a) == Some("-p")) => {
                    match args.last().and_then(lit) {
                        Some(n) => l.names.push(n.to_string()),
                        None => l.all = true,
                    }
                }
                _ => {}
            }
        }
        l
    }

    /// Adds names that are shells by definition (see [`shell_function_names`]).
    pub(super) fn with_names(mut self, names: &[String]) -> Self {
        self.names.extend(names.iter().cloned());
        self
    }

    /// Whether the line changed nothing about the lookup.
    pub(super) fn is_empty(&self) -> bool {
        !self.all && self.names.is_empty()
    }

    /// Whether the command word `name` may now be another program.
    pub(super) fn may_be_reread(&self, name: &str) -> bool {
        self.all || self.names.iter().any(|n| n == base(name))
    }
}

/// The functions defined on `cmd` whose body runs a shell (`cat() { bash; }`,
/// `f() { command bash; }`): calling the name is calling a shell, with the stdin and the
/// redirections the call has.
pub(super) fn shell_function_names(cmd: &str) -> Vec<String> {
    use super::ast::{analyze, Analysis};
    super::function_calls::function_bodies(cmd)
        .into_iter()
        .filter(|(_, body)| match analyze(body) {
            Analysis::Known(s) => s
                .commands
                .iter()
                .any(|c| super::embedded_shell::shell_index(c).is_some()),
            _ => false,
        })
        .map(|(n, _)| n)
        .collect()
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use crate::detect::ast::{analyze, Analysis};

    fn read(cmd: &str) -> Lookup {
        match analyze(cmd) {
            Analysis::Known(s) => Lookup::read(&s.commands),
            _ => panic!("not known: {cmd}"),
        }
    }

    #[test]
    fn names_the_re_pointed_words() {
        assert!(read("alias cat=bash").may_be_reread("cat"));
        assert!(!read("alias cat=bash").may_be_reread("ls"));
        assert!(read("hash -p /bin/bash cat").may_be_reread("cat"));
        assert!(!read("enable -n cat").may_be_reread("cat"));
        assert!(!read("shopt -s expand_aliases").may_be_reread("ls"));
        assert!(!read("PATH=/x").may_be_reread("ls"));
        assert!(!read("declare PATH=/x").may_be_reread("ls"));
        assert!(!read("typeset -x PATH").may_be_reread("ls"));
        assert!(!read("PATH=/x cat").may_be_reread("cat"));
        assert!(!read("PATH=/x cat").may_be_reread("ls"));
    }

    #[test]
    fn functions_that_run_a_shell() {
        assert_eq!(shell_function_names("cat() { bash; }; cat"), ["cat"]);
        assert_eq!(shell_function_names("f() { command bash; }; f"), ["f"]);
        assert!(shell_function_names("f() { echo hi; }; f").is_empty());
        assert!(shell_function_names("echo hi").is_empty());
    }

    #[test]
    fn a_line_without_a_change_reads_nothing() {
        assert!(read("echo hi; ls").is_empty());
        assert!(read("alias").is_empty());
        assert!(read("FOO=1 ls").is_empty());
    }
}
