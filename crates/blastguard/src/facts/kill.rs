//! `kill` の事実抽出 (task facts-lib, spec §4 / §10)。
//!
//! option 文法は `crate::detect::kill` (`kill_all_processes`) と同一にする:
//! `-l`/`-L`/`--list`/`--table` は list mode、`-s`/`-n`/`--signal`/`--signal=`/
//! `-sSIG`/`-nNUM` はシグナルを指定、最初の他の `-WORD` はシグナル、`--` 以降と
//! シグナル指定後の語は PID オペランド。
//!
//! ここは事実を返すだけで、遮断・確認などの判定は持たない。
//! 抽出できない形は空や既定値に潰さず [`Determination::Undetermined`] にする:
//! オプション位置の実行時展開、またはシグナルが未確定のときの PID オペランドの
//! 実行時展開 (シグナルが静的に確定していれば、シグナルは Known のまま
//! `KillFacts::pids_undetermined` に理由を持つ。ユーザー裁定 2026-12-01)
//! (展開: `$x`・glob・波括弧・チルダ)、引用符内の command substitution、
//! 未閉じの引用符、kill が複数ある、kill が先頭以外に現れる (ラッパー経由の可能性)、
//! `-s` などの引数欠落。
//!
//! 語分割は detect 側の private な `words` を参照できないため、ここに最小の実装を
//! 持つ。detect 側の統合は後続の kill-migrate タスクで扱う。

use harness_core::verdict::Determination;

/// `kill` 1 回分の事実。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillFacts {
    /// 指定シグナル。`-9`/`-s KILL`/`-sKILL`/`-n 9`/`--signal=KILL` を
    /// 先頭のダッシュ無しの語として保持する。未指定は `None`。
    pub signal: Option<String>,
    /// `-l`/`-L`/`--list`/`--table` が現れたら true。
    pub list_mode: bool,
    /// PID オペランド (引用符・リダイレクト除去後の語、出現順)。
    pub pids: Vec<String>,
    /// PID オペランドに実行時展開 (`$pid`・glob 等) があり、`pids` が不完全なとき
    /// その理由。展開された語は `pids` に入れない。`Some` のとき `pids` は
    /// 「少なくともこれらは含む」であって完全な列ではない。シグナルが静的に
    /// 確定している場合にだけ設定される (未確定なら全体が Undetermined)。
    pub pids_undetermined: Option<String>,
    /// シグナル (と list mode) が確定できないときその理由。`signal` は `None`。
    /// 設定される場合: (1) シグナル指定の後ろに unquoted の実行時展開語
    /// (`$$` `$!` `$PPID` と引用符付き 1 語を除く) がある。bash の kill は `-0` の
    /// 後ろでも展開結果の `-s 9` でシグナルを読み直す (ユーザー裁定 2026-12-01)。
    /// (2) kill と分かっているセグメントを [`extract_segment_lenient`] で読んだとき、
    /// オプション位置の展開・引数欠落などでシグナルを読めない。
    pub signal_undetermined: Option<String>,
}

/// コマンドから kill の事実を抽出する。
///
/// - `Known(None)`: kill コマンドは現れない (stdin をスクリプトとして実行するシェルも無い)。
/// - `Known(Some(f))`: kill を 1 つ抽出できた。
/// - `Undetermined(_)`: kill が現れる (または現れうる) が facts を確定できない。
pub fn extract(command: &str) -> Determination<Option<KillFacts>> {
    let segments = match split(command) {
        Ok(s) => s,
        Err(why) => return Determination::undetermined(why),
    };
    let mut kill_args: Vec<&[Word]> = Vec::new();
    for seg in &segments {
        let start = seg
            .iter()
            .position(|w| !is_assignment(&w.text))
            .unwrap_or(seg.len());
        let Some(first) = seg.get(start) else {
            continue;
        };
        if first.expanded {
            return Determination::undetermined("コマンド名が実行時に展開される");
        }
        let rest = seg.get(start + 1..).unwrap_or(&[]);
        if basename(&first.text) == "kill" {
            kill_args.push(rest);
        } else if rest.iter().any(|w| basename(&w.text) == "kill") {
            return Determination::undetermined(
                "kill が先頭以外の位置にあり、ラッパー経由の可能性がある",
            );
        } else if rest.iter().any(|w| embeds_kill_token(&w.text)) {
            // `bash -c 'kill -9 1'` / `eval 'kill ..'` のように、kill が引用符で
            // 1 語に包まれると語単位の照合では見えない。包まれた中身を解析せず、
            // kill が現れうるものとして Undetermined にする。
            return Determination::undetermined(
                "kill が引用符で包まれた語の中にあり、シェル経由で実行されうる",
            );
        } else if is_shell_wrapper(basename(&first.text)) && rest.iter().any(|w| w.expanded) {
            return Determination::undetermined("シェル包みの引数が実行時展開で、kill を含みうる");
        } else if runs_stdin_as_script(basename(&first.text), rest) {
            // `curl URL | sh` / `sh < file` / `bash -s` のように stdin をスクリプトとして
            // 実行するシェルは、kill を含むかをこの層では見えない。
            return Determination::undetermined(
                "シェルが stdin をスクリプトとして実行し、kill を含みうる",
            );
        }
    }
    match kill_args.as_slice() {
        [] => Determination::Known(None),
        [args] => parse_kill_args(args),
        _ => Determination::undetermined("kill が 1 つのコマンド列に複数ある"),
    }
}

/// 語分割後の 1 語。`expanded` は実行時にしか値が決まらない語 (`$x` 等) を表す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Word {
    pub(super) text: String,
    pub(super) expanded: bool,
    /// 展開がすべて二重引用符の中にある (`"$x"`)。単語分割されず 1 語のまま渡る。
    quoted_only: bool,
}

/// オプション文法の読み結果 (厳密抽出と寛容抽出で共通)。
struct Opts {
    signal: Option<String>,
    list_mode: bool,
    /// オプションが終わった位置 (以降は PID オペランド)。
    end: usize,
    /// `-s` などの引数欠落 (読み取れなかった)。
    missing_arg: Option<String>,
}

/// bash の kill builtin に合わせたオプション文法。`-l`/`-L`/`--list`/`--table` は list
/// mode、`-s`/`-n`/`--signal`/`--signal=`/`-sSIG`/`-nNUM` はシグナル、最初の他の
/// `-WORD` もシグナル、`--` と最初の非オプション語でオプションが終わる。
fn parse_options(words: &[&str]) -> Opts {
    let mut signal: Option<String> = None;
    let mut list_mode = false;
    let mut missing_arg: Option<String> = None;
    let mut i = 0;
    while let Some(&w) = words.get(i) {
        match w {
            "-l" | "-L" | "--list" | "--table" => {
                list_mode = true;
                i += 1;
            }
            "-s" | "-n" | "--signal" => match words.get(i + 1) {
                Some(v) => {
                    signal = Some((*v).to_string());
                    i += 2;
                }
                None => {
                    missing_arg = Some(format!("kill {w} の引数がない"));
                    break;
                }
            },
            "-q" | "--queue" => match words.get(i + 1) {
                Some(_) => i += 2,
                None => {
                    missing_arg = Some(format!("kill {w} の引数がない"));
                    break;
                }
            },
            "--" => {
                i += 1;
                break;
            }
            _ => {
                if let Some(v) = w.strip_prefix("--signal=") {
                    signal = Some(v.to_string());
                    i += 1;
                } else if w.starts_with("--list=") {
                    list_mode = true;
                    i += 1;
                } else if let Some(v) = w
                    .strip_prefix("-s")
                    .filter(|v| v.starts_with(|c: char| c.is_ascii_alphabetic()))
                {
                    signal = Some(v.to_string());
                    i += 1;
                } else if let Some(v) = w
                    .strip_prefix("-n")
                    .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                {
                    signal = Some(v.to_string());
                    i += 1;
                } else if let Some(v) = w.strip_prefix('-').filter(|v| !v.is_empty()) {
                    if signal.is_some() {
                        break;
                    }
                    signal = Some(v.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
        }
    }
    Opts {
        signal,
        list_mode,
        end: i,
        missing_arg,
    }
}

const EXPANDED: &str = "kill の引数に実行時展開 ($・glob・波括弧・チルダ) がある";

/// 数値のみに展開される特殊パラメータ (`$$` `$!` `$PPID`)。オプションを含みえない。
fn is_numeric_special_param(text: &str) -> bool {
    matches!(text, "$$" | "$!" | "$PPID" | "${PPID}")
}

/// シグナル指定の後ろに、シグナル指定 (`-s 9` など) へ展開されうる語があるか。
/// bash の kill は `-0` の後ろでも `-s` を読み直すので、位置 0 のシグナルが確定して
/// いても実際のシグナルは不明になりうる。数値の特殊パラメータと、引用符付きで
/// 1 語のまま渡る展開 (`"$pid"`: 単語分割されず `-s 9` に割れない) は数えない。
fn signal_may_be_reread(signal: &Option<String>, operands: &[Word]) -> bool {
    signal.is_some()
        && operands.iter().enumerate().any(|(j, w)| {
            if !w.expanded || is_numeric_special_param(&w.text) {
                return false;
            }
            // 引用符付きの展開は 1 語のまま渡るので、それだけなら読み直しにならない。
            // ただし (a) 複数語に展開しうるもの (`"$@"` `"${a[@]}"` `"${a[*]}"`)、
            // (b) 後ろに語が続くもの (`"$a" 9`: `-s` とその引数になりうる) は別。
            let multiword = w.text.contains(['@', '*']);
            let followed = j + 1 < operands.len();
            !w.quoted_only || multiword || followed
        })
}

fn parse_kill_args(args: &[Word]) -> Determination<Option<KillFacts>> {
    let words: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
    let o = parse_options(&words);
    if let Some(why) = o.missing_arg {
        return Determination::undetermined(why);
    }
    // オプション位置 (シグナル・list mode を決める語) の展開は事実を確定できない。
    if args.get(..o.end).unwrap_or(&[]).iter().any(|w| w.expanded) {
        return Determination::undetermined(EXPANDED);
    }
    let operands = args.get(o.end..).unwrap_or(&[]);
    let pids_expanded = operands.iter().any(|w| w.expanded);
    // シグナルが静的に確定していないとき、展開された語がシグナルや
    // オプションを含みうるので全体を Undetermined にする。
    if pids_expanded && o.signal.is_none() {
        return Determination::undetermined(EXPANDED);
    }
    // bash の kill は位置 0 のシグナルの後ろの展開結果 (`-s 9`) でシグナルを読み直す。
    let reread = signal_may_be_reread(&o.signal, operands);
    let pids = operands
        .iter()
        .filter(|w| !w.expanded)
        .map(|w| w.text.clone())
        .collect();
    Determination::Known(Some(KillFacts {
        signal: if reread { None } else { o.signal },
        list_mode: !reread && o.list_mode,
        pids,
        pids_undetermined: pids_expanded.then(|| EXPANDED.to_string()),
        signal_undetermined: reread.then(|| {
            "シグナル指定の後ろに unquoted の実行時展開語があり、シグナルを読み直しうる".to_string()
        }),
    }))
}

/// kill と分かっているセグメント (`args` は `kill` の後ろの語、空白分割のまま) を、
/// [`extract`] が Undetermined にした場合の寛容な読み。
///
/// 厳密な抽出は未閉じの引用符・オプション位置の展開 (`kill $sig -1`) などで全体を
/// Undetermined にし、確定している語 (`-1`) まで捨てる。ここでは確定できない部分を
/// `signal_undetermined` / `pids_undetermined` として明示したまま、確定している語を
/// `pids` に残す (引用符文字は落とす。実行時展開を含む語は入れない)。
/// 判定は持たない: 規則 (engine) が、未確定のキーがあっても確定している語で
/// deny が一致するかを決める。
pub fn extract_segment_lenient(args: &[&str]) -> KillFacts {
    const WHY: &str =
        "kill の引数を厳密に読めない (未閉じの引用符・オプション位置の実行時展開など)";
    // 空白分割のままの語から、リダイレクトと引用符文字を落とした語を作る。
    // 実行時展開らしい語 (`$` `` ` `` glob `(` `)` 等を含む) は expanded とする。
    let words: Vec<Word> = args
        .iter()
        .filter(|w| !w.contains(['<', '>']))
        .filter_map(|w| {
            let text = w.replace(['\'', '"'], "");
            let quoted_only = w.len() >= 2
                && w.starts_with('"')
                && w.ends_with('"')
                && !w.contains(['`', '(', ')']);
            (!text.is_empty()).then(|| Word {
                expanded: text.contains(['$', '`', '*', '?', '[', '{', '~', '(', ')']),
                quoted_only,
                text,
            })
        })
        .collect();
    // オプション文法は厳密抽出と同じ読み方をする。シグナル指定の `-1` を pid と
    // 読んではいけない (`kill -1 "$(cat app.pid)"`)。
    let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let o = parse_options(&texts);
    let operands = words.get(o.end..).unwrap_or(&[]);
    let option_expanded = words.get(..o.end).unwrap_or(&[]).iter().any(|w| w.expanded);
    let operand_expanded = operands.iter().any(|w| w.expanded);
    let signal_unknown = o.missing_arg.is_some()
        || option_expanded
        || (operand_expanded && o.signal.is_none())
        || signal_may_be_reread(&o.signal, operands);
    let pids = operands
        .iter()
        .filter(|w| !w.expanded)
        .map(|w| w.text.clone())
        .collect();
    KillFacts {
        signal: if signal_unknown { None } else { o.signal },
        list_mode: !signal_unknown && o.list_mode,
        pids,
        // 厳密に読めなかったので、読めなかった部分に pid が残りうる。
        pids_undetermined: Some(WHY.to_string()),
        signal_undetermined: signal_unknown.then(|| WHY.to_string()),
    }
}

/// 語の中に、区切り (空白・`;&|(){}` 等) で分けた `kill` トークンがあるか。
fn embeds_kill_token(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || ";&|(){}`$\"'".contains(c))
        .any(|t| basename(t) == "kill")
}

fn is_shell_wrapper(name: &str) -> bool {
    matches!(
        name,
        "bash" | "sh" | "zsh" | "dash" | "ksh" | "ash" | "eval" | "source" | "."
    )
}

/// `name` が対話シェルで、`-c` もスクリプトファイル引数も無く stdin から読むか
/// (`-s` 指定ありも stdin)。`-c` を含む短いオプション束があれば false。
fn runs_stdin_as_script(name: &str, rest: &[Word]) -> bool {
    if !matches!(name, "bash" | "sh" | "zsh" | "dash" | "ksh" | "ash") {
        return false;
    }
    let mut has_s = false;
    let mut operand = false;
    for w in rest {
        match w.text.strip_prefix('-') {
            Some(short) if !short.starts_with('-') && !short.is_empty() => {
                if short.contains('c') {
                    return false;
                }
                has_s |= short.contains('s');
            }
            Some(_) if w.text == "--" => {}
            Some(_) => {}
            None => operand = true,
        }
    }
    has_s || !operand
}

pub(super) fn basename(text: &str) -> &str {
    text.rsplit('/').next().unwrap_or(text)
}

pub(super) fn is_assignment(text: &str) -> bool {
    let Some((name, _)) = text.split_once('=') else {
        return false;
    };
    let mut cs = name.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Default)]
struct Splitter {
    segments: Vec<Vec<Word>>,
    words: Vec<Word>,
    cur: String,
    in_word: bool,
    expanded: bool,
    /// `expanded` のうち、引用符の外の展開 (`$x`・glob・波括弧・チルダ・`$(`) がある。
    unquoted_exp: bool,
    /// 直前のリダイレクト演算子の対象語 (次の語) を捨てる。
    skip_next: bool,
    /// 直前がリダイレクト演算子 (`>` `<`) なら、続く `&` `|` は演算子の一部。
    after_redirect: bool,
    backtick_open: bool,
}

impl Splitter {
    fn push_char(&mut self, c: char) {
        self.in_word = true;
        self.cur.push(c);
    }

    fn finish_word(&mut self) {
        if !self.in_word {
            return;
        }
        let text = std::mem::take(&mut self.cur);
        let expanded = std::mem::take(&mut self.expanded);
        let quoted_only = expanded && !std::mem::take(&mut self.unquoted_exp);
        self.in_word = false;
        if std::mem::take(&mut self.skip_next) {
            return;
        }
        self.words.push(Word {
            text,
            expanded,
            quoted_only,
        });
    }

    /// 次の語がコマンド位置か。セグメントの先頭 (`;` `&&` `||` `|` `(` `{` 等の直後は
    /// `end_segment` で空になる)、または予約語 (`then` `do` `else` ...) の直後。
    fn at_command_position(&self) -> bool {
        // 先行する語がすべて、コマンド位置に置かれた予約語 (または代入) のときだけ。
        // `kill -9 then { -1 }` の `then` は引数なので、その後の `{` はコマンド位置ではない。
        self.words.iter().all(|w| {
            !w.expanded
                && (is_assignment(&w.text)
                    || matches!(
                        w.text.as_str(),
                        "then" | "do" | "else" | "elif" | "if" | "while" | "until" | "!" | "time"
                    ))
        })
    }

    fn end_segment(&mut self) {
        self.finish_word();
        let words = std::mem::take(&mut self.words);
        if !words.is_empty() {
            self.segments.push(words);
        }
    }

    /// 実行時にしか決まらない語を 1 つ置き、区切る (`$(` `` ` `` `<(` の入口など)。
    fn expanded_boundary(&mut self) {
        self.expanded = true;
        self.unquoted_exp = true;
        self.in_word = true;
        self.end_segment();
    }

    fn redirect(&mut self) {
        // `2>` の fd 番号は語ではなくリダイレクトの一部。
        if self.in_word
            && !self.expanded
            && !self.cur.is_empty()
            && self.cur.bytes().all(|b| b.is_ascii_digit())
        {
            self.cur.clear();
            self.in_word = false;
        }
        self.finish_word();
        self.skip_next = true;
        self.after_redirect = true;
    }
}

pub(super) fn split(command: &str) -> Result<Vec<Vec<Word>>, String> {
    let mut sp = Splitter::default();
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        let after_redirect = std::mem::take(&mut sp.after_redirect);
        match c {
            ' ' | '\t' => sp.finish_word(),
            '\n' | ';' | '(' | ')' => sp.end_segment(),
            '\'' => {
                sp.in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(d) => sp.cur.push(d),
                        None => return Err("閉じられていない単一引用符がある".to_string()),
                    }
                }
            }
            '"' => {
                sp.in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(e @ ('"' | '\\' | '$' | '`')) => sp.cur.push(e),
                            Some('\n') => {}
                            Some(e) => {
                                sp.cur.push('\\');
                                sp.cur.push(e);
                            }
                            None => return Err("閉じられていない二重引用符がある".to_string()),
                        },
                        Some('$') => {
                            if chars.peek() == Some(&'(') {
                                return Err("引用符内の command substitution がある".to_string());
                            }
                            sp.expanded = true;
                            sp.cur.push('$');
                        }
                        Some('`') => {
                            return Err("引用符内のバッククオートがある".to_string());
                        }
                        Some(d) => sp.cur.push(d),
                        None => return Err("閉じられていない二重引用符がある".to_string()),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(e) => sp.push_char(e),
                None => sp.push_char('\\'),
            },
            '#' if !sp.in_word => {
                while chars.peek().is_some_and(|&d| d != '\n') {
                    chars.next();
                }
            }
            '$' => {
                sp.push_char('$');
                sp.expanded = true;
                sp.unquoted_exp = true;
                if chars.peek() == Some(&'(') {
                    chars.next();
                    sp.end_segment();
                }
            }
            '`' => {
                if sp.backtick_open {
                    sp.backtick_open = false;
                    sp.end_segment();
                } else {
                    sp.backtick_open = true;
                    sp.expanded_boundary();
                }
            }
            '<' | '>' => {
                if chars.peek() == Some(&'(') {
                    chars.next();
                    sp.expanded_boundary();
                } else {
                    sp.redirect();
                }
            }
            '&' | '|' if after_redirect => {}
            '&' if chars.peek() == Some(&'>') => {}
            '&' | '|' => sp.end_segment(),
            // A lone `{` followed by whitespace is the brace-group reserved word
            // (`{ cmd; }`, `f() { cmd; }`), not a glob: it separates. Only at command
            // position: in argument position (`kill -9 { -1 }`) it is an ordinary word
            // and must not split the command.
            '{' if !sp.in_word
                && sp.at_command_position()
                && chars.peek().is_some_and(|n| n.is_whitespace()) =>
            {
                sp.end_segment();
            }
            '*' | '?' | '[' | '{' | '~' => {
                sp.push_char(c);
                sp.expanded = true;
                sp.unquoted_exp = true;
            }
            other => sp.push_char(other),
        }
    }
    if sp.backtick_open {
        return Err("閉じられていないバッククオートがある".to_string());
    }
    sp.end_segment();
    Ok(sp.segments)
}
