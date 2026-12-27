//! `~<name>` (tilde-prefix with a login name), backlog 9aecb71c.
//!
//! Bash expands `~yuki/.fde/x` to that account's passwd home, so `~<own login name>` IS the
//! account home and must be judged exactly like `~`, `$HOME` and the absolute spelling.
//! The account's own name is read from the passwd entry of the current uid (the same source
//! as `harness_core::config::account_home`, which fixes the state dir), never from `$USER`.
//!
//! Resolution rules (fail closed, CLAUDE.md section 3):
//! * the own login name: `account_home()`;
//! * any other name: `getpwnam_r`; the entry's home when it exists;
//! * a name that is not a plain login-name spelling (quoted or odd characters), or that
//!   cannot be resolved (no such account, lookup failure): `None` = undetermined. Callers
//!   deny it when the word could name a write target; they never treat `None` as "elsewhere".
//!
//! Not covered: a program text (interpreter source) naming `~<other account>/.fde` where that
//! other account's home differs from the account home is not matched (it is not the state dir).

use std::ffi::{CStr, CString};

/// Whether `name` is a plain login-name spelling safe to look up.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// The current uid's passwd login name (`getpwuid_r`), `None` when it cannot be read.
fn own_name() -> Option<String> {
    let mut buf = vec![0u8; 1024];
    loop {
        // SAFETY: zeroed passwd is a valid out-parameter for getpwuid_r.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: all pointers are valid for the stated lengths.
        let rc = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && buf.len() < (1 << 20) {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() || pwd.pw_name.is_null() {
            return None;
        }
        // SAFETY: non-null NUL-terminated string inside `buf`.
        return Some(
            unsafe { CStr::from_ptr(pwd.pw_name) }
                .to_string_lossy()
                .into_owned(),
        );
    }
}

/// Home directory of account `name` via `getpwnam_r`; `None` when absent or on failure.
fn lookup_home(name: &str) -> Option<String> {
    let c = CString::new(name).ok()?;
    let mut buf = vec![0u8; 1024];
    loop {
        // SAFETY: zeroed passwd is a valid out-parameter for getpwnam_r.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: all pointers are valid for the stated lengths.
        let rc = unsafe {
            libc::getpwnam_r(
                c.as_ptr(),
                &mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && buf.len() < (1 << 20) {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        // SAFETY: non-null NUL-terminated string inside `buf`.
        let dir = unsafe { CStr::from_ptr(pwd.pw_dir) }
            .to_string_lossy()
            .into_owned();
        return (!dir.is_empty()).then_some(dir);
    }
}

/// The home directory `~<name>` expands to, `None` = undetermined (see the module docs).
pub(crate) fn home_of(name: &str) -> Option<String> {
    if !plain(name) {
        return None;
    }
    if own_name().as_deref() == Some(name) {
        if let Some(h) = harness_core::config::account_home() {
            return h.to_str().map(str::to_string);
        }
    }
    lookup_home(name)
}

/// [`home_of`] for the tilde-prefix text `chars` (`~name`, the part before the first `/`).
/// Any quoted character means bash does not expand it: `None`.
pub(crate) fn home_of_prefix(chars: &[(char, bool)]) -> Option<String> {
    let name = chars.get(1..)?;
    if name.iter().any(|&(_, q)| q) {
        return None;
    }
    home_of(&name.iter().map(|&(c, _)| c).collect::<String>())
}

/// Whether `chars` starts with an unquoted `~` followed by a name (a `~user` form).
pub(crate) fn is_user_form(chars: &[(char, bool)]) -> bool {
    chars.first() == Some(&('~', false)) && !matches!(chars.get(1), None | Some(&('/', _)))
}

/// Spellings `~<name>/<rest>` for every `~<name>/` occurrence in `command` whose account is
/// the account home or cannot be resolved (fail closed), for each `rest` in `rests`.
pub(crate) fn text_spellings(command: &str, rests: &[String]) -> Vec<String> {
    let acct = harness_core::config::account_home().and_then(|h| h.to_str().map(str::to_string));
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = command[from..].find('~') {
        let start = from + i + 1;
        from = start;
        let name: String = command[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
            .collect();
        if name.is_empty() || !command[start + name.len()..].starts_with('/') {
            continue;
        }
        let other = matches!((home_of(&name), &acct), (Some(h), Some(a)) if &h != a);
        if other {
            continue;
        }
        for r in rests {
            out.push(format!("~{name}/{r}"));
        }
    }
    out
}
