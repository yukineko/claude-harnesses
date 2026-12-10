//! Unquoted redirections written directly after a word (`rm -rf /etc>log`).
//!
//! The text-based rules read a whitespace word holding `>` or `<` as a redirection token and drop
//! it from the operands (`words::is_redirect_token`), so `/etc>log` hid `/etc` from `rm`. The
//! line is analysed with a space before such an operator (`/etc >log`): the shell reads both
//! spellings the same way. Quoted, escaped and `$'..'` text is left as written, as are the fd
//! prefix (`2>`), `&>`, `>&`, `>>`, `<<`, `<(`, `>(` and `>|` operators, which already start at a
//! word boundary or continue an operator.

/// `cmd` with a space inserted before each unquoted `>` / `<` that directly follows a word
/// character. Unchanged (no allocation of a different text) when nothing is attached.
pub(crate) fn pad_attached_redirects(cmd: &str) -> String {
    let chars: Vec<char> = cmd.chars().collect();
    let mut out = String::with_capacity(cmd.len() + 8);
    let mut i = 0;
    let (mut single, mut double) = (false, false);
    while i < chars.len() {
        let c = chars[i];
        if single {
            out.push(c);
            single = c != '\'';
            i += 1;
            continue;
        }
        if c == '\\' {
            out.push(c);
            if let Some(&n) = chars.get(i + 1) {
                out.push(n);
            }
            i += 2;
            continue;
        }
        if double {
            out.push(c);
            double = c != '"';
            i += 1;
            continue;
        }
        match c {
            '\'' => single = true,
            '"' => double = true,
            '>' | '<' if i > 0 && attached_to_word(&chars, i) => out.push(' '),
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Whether the operator at `i` directly follows a word character that is not an fd number
/// prefix (`2>`) or part of another operator.
fn attached_to_word(chars: &[char], i: usize) -> bool {
    let prev = chars[i - 1];
    if prev.is_whitespace() || matches!(prev, '>' | '<' | '&' | '|' | '(' | ')' | ';' | '$' | '`') {
        return false;
    }
    if prev.is_ascii_digit() {
        // `2>` / `10<`: the digits are an fd when the whole word is digits.
        let mut j = i;
        while j > 0 && chars[j - 1].is_ascii_digit() {
            j -= 1;
        }
        if j == 0 || chars[j - 1].is_whitespace() || matches!(chars[j - 1], ';' | '|' | '&' | '(') {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::pad_attached_redirects as pad;

    #[test]
    fn pads_only_attached_unquoted_operators() {
        assert_eq!(pad("rm -rf /etc>log"), "rm -rf /etc >log");
        assert_eq!(pad("echo a<b"), "echo a <b");
        assert_eq!(pad("rm /etc/hosts>x 2>&1"), "rm /etc/hosts >x 2>&1");
        assert_eq!(pad("echo 'a>b' \"c>d\" e\\>f"), "echo 'a>b' \"c>d\" e\\>f");
        assert_eq!(pad("cmd &>f >>g <<EOF"), "cmd &>f >>g <<EOF");
        assert_eq!(pad("diff <(ls) >(cat) $(a)"), "diff <(ls) >(cat) $(a)");
        assert_eq!(pad("echo $((1>2))"), "echo $((1>2))");
    }
}
