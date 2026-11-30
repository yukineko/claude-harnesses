//! セグメント facts: `argv` / `tool` / `cwd` / `env` (task facts-lib, spec §4 / §10)。
//!
//! コマンド文字列を `;` `&&` `||` `|` `&` 改行で単純コマンド (セグメント) に分け、
//! セグメントごとに事実を返す。この層は**事実だけ**を返し、判定は持たない。
//! 抽出できなかった fact は空・既定値に潰さず [`Determination::Undetermined`] にする。
//! fact は互いに独立で、例えば cwd だけが不明でも argv は Known のまま返す。
//!
//! # 追跡の範囲 — 許可リスト (これ以外は Undetermined に倒す)
//!
//! 後続セグメントへ cwd / env の変化を Known として伝えてよいのは、次を**すべて**満たす
//! セグメントだけ。形を個別に解釈する拒否リストにはしない (未知の形が穴になるため)。
//!
//! - トップレベルの単純コマンド: 予約語 (`if`/`!`/`time`/`{` 等)・brace group・
//!   関数定義・サブシェル・パイプのどの要素でもなく、`&` 付きでなく、`||` の後でもなく、
//!   wrapper (`env`/`command`/`builtin`) も先頭の `VAR=val` も含まない。
//! - かつ次のいずれか: `cd <絶対パス | ./ ../ で始まる確定パス>` (オプションは
//!   `-L`/`-P`/`--` のみ・`..` は文字列上で畳む・symlink は解決しない)、
//!   `export K=V` (値が確定)。
//! - 次のセグメントへの区切りが `;`・`&&`・改行。
//!
//! それ以外の形で cd / pushd / popd / export / 代入 / env 等を含むなら、以降の cwd / env
//! を Undetermined にする。具体的には:
//!
//! - 相対 cd (`/` `./` `../` で始まらない) の後の cwd は Undetermined (CDPATH があると
//!   移動先が変わる。ユーザー裁定 2026-11-30)。
//! - `if`/`while`/`until`/`for`/`select`/`case`/brace group/`function`/`coproc` の
//!   本体にある cd / export は条件付き・遅延実行として適用せず Undetermined。ループは
//!   本体に cwd / 環境を変えうる語があれば、ループに入る前から Undetermined にする。
//! - `( ... )` は中で状態が動いたら (外へは漏れないが) 外側の以降も Undetermined。
//! - `pushd`/`popd`/`source`/`.`/`eval`・`unset`/`declare`/`set` 等・代入のみの
//!   セグメント・`export` の非代入形・`env` のオプション・コマンド語が実行時展開の
//!   セグメント・`exec`/`sudo`/`nohup` 等の包みで cd 等を起動する形の後は Undetermined。
//! - 関数定義 (`function f { ..}`・`coproc`) の後は cwd / env とも Undetermined。
//! - `VAR=val cmd`・`env VAR=val cmd` の代入は、そのコマンド自身の env にだけ Known で
//!   載せ、後続には伝えない。
//! - wrapper 剥離: `env`・`command`・`builtin` と、シェル包み (`bash -c` 等・`eval`) は
//!   中身を再帰的に解析し、中身のセグメントを返す (包んだシェル自身は tool にしない)。
//!   `sudo`/`nohup`/`timeout` 等は剥離しない (argv[0] のまま報告する)。
//! - 未対応の構文 (here-document・`f()` 形の関数定義・対応しない括弧・未閉じの引用符)
//!   は全体を Undetermined にする。

use super::kill::{basename, is_assignment};
use harness_core::verdict::Determination;
use std::iter::Peekable;
use std::str::Chars;

/// 再帰解析 (`bash -c` の入れ子) の深さ上限。超えたら Undetermined。
const MAX_DEPTH: usize = 4;

/// セグメントが実行される作業ディレクトリ。「不明」は `Determination::Undetermined`
/// で表し、この型には入れない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cwd {
    /// このコマンド列の中で cd 等が (このセグメントより前に) 効いていない。
    /// = 呼び出し時の cwd をそのまま使う。
    Inherited,
    /// 字句的に確定した作業ディレクトリ (`..` 畳み込み済み)。相対パスは
    /// 呼び出し時 cwd からの相対を表す。
    Dir(String),
}

/// コマンド 1 セグメントの facts。各 fact は独立に Known / Undetermined を持つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentFacts {
    /// §4 `argv`: quote 解決・redirect 除去・先頭の `VAR=val` 除去・wrapper 剥離後の
    /// 引数列。実行時展開を含む語が 1 つでもあれば Undetermined。
    pub argv: Determination<Vec<String>>,
    /// §4 `tool`: argv[0] の basename。コマンド語が実行時展開なら Undetermined。
    pub tool: Determination<String>,
    /// §4 `cwd`: このセグメントが走る作業ディレクトリ (自身の cd の効果は含まない)。
    pub cwd: Determination<Cwd>,
    /// §4 `env`: 追跡済み環境変数代入 (出現順、値は quote 解決済み)。
    /// 親プロセスから継承した環境は含まない。
    pub env: Determination<Vec<(String, String)>>,
}

type Env = Vec<(String, String)>;

/// 呼び出しを跨いで持ち回る追跡状態。
#[derive(Clone, PartialEq)]
struct State {
    cwd: Determination<Cwd>,
    env: Determination<Env>,
}

/// コマンド文字列をセグメントに分け、出現順に facts を返す。
/// パース不能 (未閉じの引用符など) やセグメントが無い場合は外側の Undetermined。
pub fn extract(command: &str) -> Determination<Vec<SegmentFacts>> {
    let mut state = State {
        cwd: Determination::Known(Cwd::Inherited),
        env: Determination::Known(Vec::new()),
    };
    match run(command, &mut state, 0) {
        Ok(v) if v.is_empty() => Determination::undetermined("コマンドにセグメントが無い"),
        Ok(v) => Determination::Known(v),
        Err(why) => Determination::undetermined(why),
    }
}

// ------------------------------------------------------------------ lexer

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sep {
    Start,
    Semi,
    And,
    Or,
    Pipe,
    Bg,
}

#[derive(Debug, Clone)]
struct Tok {
    text: String,
    /// 実行時にしか値が決まらない語 (`$x` / `$(..)` / `` `..` `` / glob / 波括弧 / チルダ)。
    expanded: bool,
    /// 引用符を 1 つでも含む語。
    quoted: bool,
}

#[derive(Clone)]
struct RawSeg {
    words: Vec<Tok>,
    before: Sep,
    after: Sep,
}

enum Event {
    Seg(RawSeg),
    Open,
    Close,
}

type Cs<'a> = Peekable<Chars<'a>>;

#[derive(Default)]
struct Lexer {
    events: Vec<Event>,
    words: Vec<Tok>,
    cur: String,
    in_word: bool,
    expanded: bool,
    quoted: bool,
    skip_next: bool,
    before: Option<Sep>,
}

impl Lexer {
    fn push_char(&mut self, c: char) {
        self.in_word = true;
        self.cur.push(c);
    }

    fn finish_word(&mut self) {
        if !self.in_word {
            return;
        }
        let text = std::mem::take(&mut self.cur);
        let mut expanded = std::mem::take(&mut self.expanded);
        let quoted = std::mem::take(&mut self.quoted);
        self.in_word = false;
        if !quoted && matches!(text.as_str(), "{" | "[" | "[[") {
            expanded = false;
        }
        if std::mem::take(&mut self.skip_next) {
            return;
        }
        self.words.push(Tok {
            text,
            expanded,
            quoted,
        });
    }

    fn end_segment(&mut self, after: Sep) {
        self.finish_word();
        self.skip_next = false;
        let before = self.before.unwrap_or(Sep::Start);
        if !self.words.is_empty() {
            let words = std::mem::take(&mut self.words);
            self.events.push(Event::Seg(RawSeg {
                words,
                before,
                after,
            }));
        }
        self.before = Some(after);
    }

    fn redirect(&mut self, c: char, chars: &mut Cs<'_>) -> Result<(), String> {
        // `2>` の fd 番号は語ではなく redirect の一部。
        if self.in_word
            && !self.expanded
            && !self.quoted
            && !self.cur.is_empty()
            && self.cur.chars().all(|d| d.is_ascii_digit())
        {
            self.cur.clear();
            self.in_word = false;
        } else {
            self.finish_word();
        }
        if (c == '<' || c == '>') && chars.peek() == Some(&'(') {
            chars.next();
            skip_parens(chars)?;
            self.push_char(c);
            self.expanded = true;
            return Ok(());
        }
        match c {
            '<' => match chars.peek() {
                Some('<') => {
                    chars.next();
                    if chars.peek() == Some(&'<') {
                        chars.next();
                    } else {
                        return Err("here-document は未対応".to_string());
                    }
                }
                Some('&') | Some('>') => {
                    chars.next();
                }
                _ => {}
            },
            '>' => {
                if matches!(chars.peek(), Some('>') | Some('&') | Some('|')) {
                    chars.next();
                }
            }
            _ => {
                // `&>` / `&>>`: 先頭の `&` は消費済み、続く `>` を読む。
                if chars.peek() == Some(&'>') {
                    chars.next();
                    if chars.peek() == Some(&'>') {
                        chars.next();
                    }
                }
            }
        }
        self.skip_next = true;
        Ok(())
    }
}

/// `$(` / `<(` / `>(` の開き括弧を読んだ直後から、対応する `)` までを読み飛ばす。
fn skip_parens(chars: &mut Cs<'_>) -> Result<(), String> {
    let mut depth = 1usize;
    while let Some(c) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            }
            '\\' => {
                chars.next();
            }
            '\'' => loop {
                match chars.next() {
                    Some('\'') => break,
                    Some(_) => {}
                    None => return Err("閉じられていない単一引用符がある".to_string()),
                }
            },
            '"' => skip_dquote(chars)?,
            '`' => skip_backtick(chars)?,
            _ => {}
        }
    }
    Err("閉じられていない括弧がある".to_string())
}

/// 二重引用符の中身を、閉じ `"` まで (入れ子の `$(` を含めて) 読み飛ばす。
fn skip_dquote(chars: &mut Cs<'_>) -> Result<(), String> {
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(()),
            '\\' => {
                chars.next();
            }
            '$' if chars.peek() == Some(&'(') => {
                chars.next();
                skip_parens(chars)?;
            }
            '`' => skip_backtick(chars)?,
            _ => {}
        }
    }
    Err("閉じられていない二重引用符がある".to_string())
}

fn skip_backtick(chars: &mut Cs<'_>) -> Result<(), String> {
    while let Some(c) = chars.next() {
        match c {
            '`' => return Ok(()),
            '\\' => {
                chars.next();
            }
            _ => {}
        }
    }
    Err("閉じられていないバッククオートがある".to_string())
}

/// `${` の開き括弧を読んだ直後から、対応する `}` までを読み飛ばす。
fn skip_braces(chars: &mut Cs<'_>) -> Result<(), String> {
    let mut depth = 1usize;
    while let Some(c) = chars.next() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            }
            '\\' => {
                chars.next();
            }
            _ => {}
        }
    }
    Err("閉じられていない ${ がある".to_string())
}

fn lex(command: &str) -> Result<Vec<Event>, String> {
    let mut l = Lexer::default();
    let mut chars: Cs<'_> = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' => l.finish_word(),
            '\n' => l.end_segment(Sep::Semi),
            ';' => {
                if matches!(chars.peek(), Some(';') | Some('&')) {
                    chars.next();
                }
                l.end_segment(Sep::Semi);
            }
            '&' => match chars.peek() {
                Some('&') => {
                    chars.next();
                    l.end_segment(Sep::And);
                }
                Some('>') => l.redirect('&', &mut chars)?,
                _ => l.end_segment(Sep::Bg),
            },
            '|' => match chars.peek() {
                Some('|') => {
                    chars.next();
                    l.end_segment(Sep::Or);
                }
                Some('&') => {
                    chars.next();
                    l.end_segment(Sep::Pipe);
                }
                _ => l.end_segment(Sep::Pipe),
            },
            '(' => {
                if l.in_word || !l.words.is_empty() {
                    return Err("関数定義または未対応の括弧がある".to_string());
                }
                l.events.push(Event::Open);
                l.before = Some(Sep::Start);
            }
            ')' => {
                l.end_segment(Sep::Semi);
                l.events.push(Event::Close);
                l.before = Some(Sep::Semi);
            }
            '<' | '>' => l.redirect(c, &mut chars)?,
            '\'' => {
                l.in_word = true;
                l.quoted = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(d) => l.cur.push(d),
                        None => return Err("閉じられていない単一引用符がある".to_string()),
                    }
                }
            }
            '"' => {
                l.in_word = true;
                l.quoted = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(e @ ('"' | '\\' | '$' | '`')) => l.cur.push(e),
                            Some('\n') => {}
                            Some(e) => {
                                l.cur.push('\\');
                                l.cur.push(e);
                            }
                            None => return Err("閉じられていない二重引用符がある".to_string()),
                        },
                        Some('$') => {
                            l.cur.push('$');
                            l.expanded = true;
                            match chars.peek() {
                                Some('(') => {
                                    chars.next();
                                    skip_parens(&mut chars)?;
                                }
                                Some('{') => {
                                    chars.next();
                                    skip_braces(&mut chars)?;
                                }
                                _ => {}
                            }
                        }
                        Some('`') => {
                            l.cur.push('`');
                            l.expanded = true;
                            skip_backtick(&mut chars)?;
                        }
                        Some(d) => l.cur.push(d),
                        None => return Err("閉じられていない二重引用符がある".to_string()),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(e) => l.push_char(e),
                None => l.push_char('\\'),
            },
            '#' if !l.in_word => {
                while chars.peek().is_some_and(|&d| d != '\n') {
                    chars.next();
                }
            }
            '$' => {
                l.push_char('$');
                l.expanded = true;
                match chars.peek() {
                    Some('(') => {
                        chars.next();
                        skip_parens(&mut chars)?;
                    }
                    Some('{') => {
                        chars.next();
                        skip_braces(&mut chars)?;
                    }
                    _ => {}
                }
            }
            '`' => {
                l.push_char('`');
                l.expanded = true;
                skip_backtick(&mut chars)?;
            }
            '~' => {
                let at_tilde_position = l.cur.is_empty() || l.cur.ends_with(['=', ':']);
                l.push_char('~');
                if at_tilde_position {
                    l.expanded = true;
                }
            }
            '*' | '?' | '[' | '{' => {
                l.push_char(c);
                l.expanded = true;
            }
            other => l.push_char(other),
        }
    }
    l.end_segment(Sep::Semi);
    Ok(l.events)
}

// ------------------------------------------------------------------ analysis

/// 先頭にあれば取り除く複合コマンドの予約語。
const STRIP_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "do", "while", "until", "!", "{", "}", "time", "fi", "done",
    "esac",
];
/// コマンド語としては argv/tool を確定できない予約語。
const OPAQUE_KEYWORDS: &[&str] = &["for", "select", "case", "function", "coproc"];
const SHELLS: &[&str] = &["bash", "sh", "zsh", "dash", "ksh", "ash"];
/// 実行後、cwd が追跡できなくなるコマンド。
const CWD_POISON: &[&str] = &["pushd", "popd", "source", ".", "eval"];
/// 他のコマンドを起動する包み。引数に状態変更語があれば不明にする。
const WRAPPER_CMDS: &[&str] = &[
    "exec", "sudo", "doas", "nohup", "setsid", "timeout", "nice", "ionice", "stdbuf", "xargs",
    "chroot", "unbuffer", "watch", "su", "runuser", "script", "trap", "alias", "coproc",
];
/// 包みの引数にあれば cwd を変えうる語。
const CWD_WORDS: &[&str] = &["cd", "pushd", "popd", "source", ".", "eval"];
/// 包みの引数にあれば環境を変えうる語。
const ENV_WORDS: &[&str] = &[
    "export",
    "unset",
    "declare",
    "typeset",
    "local",
    "readonly",
    "set",
    "source",
    ".",
    "eval",
    "read",
    "getopts",
    "mapfile",
    "readarray",
    "printf",
];
/// 実行後、env が追跡できなくなるコマンド。
const ENV_POISON: &[&str] = &[
    "unset",
    "declare",
    "typeset",
    "local",
    "readonly",
    "set",
    "source",
    ".",
    "eval",
    "read",
    "getopts",
    "mapfile",
    "readarray",
];

/// ループ本体にあれば cwd を変えうる語。
const LOOP_CWD_WORDS: &[&str] = &["cd", "pushd", "popd", "source", ".", "eval"];
/// ループ本体にあれば環境を変えうる語 (代入形 `VAR=val` も別途見る)。`printf -v` は
/// 語単位では見分けられないので `printf` ごと含める (制限側)。
const LOOP_ENV_WORDS: &[&str] = &[
    "export",
    "unset",
    "declare",
    "typeset",
    "local",
    "readonly",
    "set",
    "source",
    ".",
    "eval",
    "read",
    "getopts",
    "mapfile",
    "readarray",
    "printf",
];

fn first_unquoted(seg: &RawSeg) -> Option<&str> {
    // 先頭の複合コマンド予約語は読み飛ばす。
    let t = seg.words.iter().find(|t| {
        t.quoted
            || t.expanded
            || !matches!(
                t.text.as_str(),
                "!" | "{" | "time" | "if" | "elif" | "then" | "else" | "do"
            )
    })?;
    (!t.quoted && !t.expanded).then_some(t.text.as_str())
}

fn starts_loop(seg: &RawSeg) -> bool {
    matches!(
        first_unquoted(seg),
        Some("while" | "until" | "for" | "select")
    )
}

/// `events[start]` で始まるループの本体 (対応する `done` まで) に cwd / 環境を変えうる語が
/// あるか。`(cwd を変えうる, 環境を変えうる)`。`done` が見つからなければ末尾まで見る。
/// 本体の語は quote / 展開の有無によらず見る (制限側)。
fn loop_body_writes(events: &[Event], start: usize) -> (bool, bool) {
    let mut depth = 0usize;
    let (mut cwd_w, mut env_w) = (false, false);
    for ev in events.iter().skip(start) {
        let Event::Seg(seg) = ev else { continue };
        if starts_loop(seg) {
            depth += 1;
        }
        for (i, t) in seg.words.iter().enumerate() {
            if i == 0 && (t.expanded || t.quoted) {
                // コマンド語が動的かもしれない。制限側に倒す。
                cwd_w = true;
                env_w = true;
            }
            let base = basename(&t.text);
            if LOOP_CWD_WORDS.contains(&base) {
                cwd_w = true;
            }
            if LOOP_ENV_WORDS.contains(&base) || is_assignment(&t.text) {
                env_w = true;
            }
        }
        if first_unquoted(seg) == Some("done") {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                break;
            }
        }
    }
    (cwd_w, env_w)
}

fn run(command: &str, state: &mut State, depth: usize) -> Result<Vec<SegmentFacts>, String> {
    if depth > MAX_DEPTH {
        return Err("シェル包みの入れ子が深すぎる".to_string());
    }
    let events = lex(command)?;
    let mut out = Vec::new();
    let mut stack: Vec<State> = Vec::new();
    let mut prev_applied = false;
    // if/while/until/for/select/case の入れ子の深さ。0 より大きい間の cd / export は
    // 条件付きなので、状態へ適用せず以降を Undetermined にする。
    let mut cond_depth: usize = 0;
    for (idx, ev) in events.iter().enumerate() {
        match ev {
            Event::Open => {
                stack.push(state.clone());
                prev_applied = false;
            }
            Event::Close => {
                match stack.pop() {
                    Some(saved) => {
                        // サブシェルの効果は外へ漏れないのが正しいが、許可リストは
                        // サブシェルを Known 伝搬の形に含めない: 中で状態が動いた
                        // (cd / export / 追跡不能) なら外側の以降も不明にする。
                        let changed = *state != saved;
                        *state = saved;
                        if changed {
                            poison_cwd(state, "サブシェル内で cwd / 環境が変わった");
                            poison_env(state, "サブシェル内で cwd / 環境が変わった");
                        }
                    }
                    None => return Err("対応する ( が無い ) がある".to_string()),
                }
                prev_applied = false;
            }
            Event::Seg(seg) => {
                // ループは本体の効果 (cd 等) が次の反復の条件部・本体先頭に及ぶので、
                // 本体に状態を変えうる語があれば、ループに入る前に状態を不明にする。
                if starts_loop(seg) {
                    let (cwd_w, env_w) = loop_body_writes(&events, idx);
                    if cwd_w {
                        poison_cwd(state, "ループ本体が cwd を変えうる");
                    }
                    if env_w {
                        poison_env(state, "ループ本体が環境を変えうる");
                    }
                }
                analyze(
                    seg.clone(),
                    state,
                    &mut prev_applied,
                    &mut cond_depth,
                    depth,
                    &mut out,
                )
            }
        }
    }
    if !stack.is_empty() {
        return Err("閉じられていない ( がある".to_string());
    }
    Ok(out)
}

fn poison_cwd(state: &mut State, why: &str) {
    state.cwd = Determination::undetermined(why);
}

fn poison_env(state: &mut State, why: &str) {
    state.env = Determination::undetermined(why);
}

fn env_with(base: &Determination<Env>, assigns: &[(String, String, bool)]) -> Determination<Env> {
    match base {
        Determination::Undetermined(_) => base.clone(),
        Determination::Known(v) => {
            if assigns.iter().any(|a| a.2) {
                Determination::undetermined("env 代入の値が実行時展開")
            } else {
                let mut v = v.clone();
                v.extend(assigns.iter().map(|(n, val, _)| (n.clone(), val.clone())));
                Determination::Known(v)
            }
        }
    }
}

fn split_assignment(t: &Tok) -> (String, String, bool) {
    let (n, v) = t.text.split_once('=').unwrap_or((t.text.as_str(), ""));
    (n.to_string(), v.to_string(), t.expanded)
}

enum ShellForm {
    /// `-c` を伴わない (スクリプトファイル実行・対話)。通常のコマンドとして扱う。
    NotC,
    Script(String),
    Undet(String),
}

fn shell_form(words: &[Tok]) -> ShellForm {
    let mut i = 1;
    let mut found_c = false;
    while let Some(t) = words.get(i) {
        let s = t.text.as_str();
        if t.expanded {
            return ShellForm::Undet("シェルの引数が実行時展開".to_string());
        }
        if s == "--" {
            i += 1;
            break;
        }
        if let Some(long) = s.strip_prefix("--") {
            if matches!(long, "rcfile" | "init-file") {
                return ShellForm::Undet("シェルのオプション引数は未対応".to_string());
            }
            i += 1;
        } else if let Some(short) = s.strip_prefix('-').filter(|v| !v.is_empty()) {
            if short.contains(['o', 'O']) {
                return ShellForm::Undet("シェルのオプション引数は未対応".to_string());
            }
            if short.contains('c') {
                found_c = true;
            }
            i += 1;
        } else if s.starts_with('+') && s.len() > 1 {
            i += 1;
        } else {
            break;
        }
    }
    if !found_c {
        return ShellForm::NotC;
    }
    match words.get(i) {
        None => ShellForm::Undet("-c にスクリプトが無い".to_string()),
        Some(t) if t.expanded => ShellForm::Undet("-c のスクリプトが実行時展開".to_string()),
        Some(t) => ShellForm::Script(t.text.clone()),
    }
}

fn analyze(
    seg: RawSeg,
    state: &mut State,
    prev_applied: &mut bool,
    cond_depth: &mut usize,
    depth: usize,
    out: &mut Vec<SegmentFacts>,
) {
    let RawSeg {
        mut words,
        before,
        after,
    } = seg;
    let was_applied = std::mem::replace(prev_applied, false);

    // 複合コマンドの予約語を剥がす。
    let mut undet: Option<String> = None;
    // 予約語を剥がした / wrapper を剥がしたセグメントは許可リストの外 (形を解釈しない)。
    let mut stripped = false;
    let mut wrapped = false;
    while let Some(t) = words.first() {
        if t.quoted || t.expanded {
            break;
        }
        if STRIP_KEYWORDS.contains(&t.text.as_str()) {
            stripped = true;
            match t.text.as_str() {
                // brace group も条件付き扱い (パイプ・`&` で閉じる群は外へ効果を漏らさない
                // ので、群の中の cd / export は許可リストの外)。
                "if" | "while" | "until" | "{" => *cond_depth += 1,
                "fi" | "done" | "esac" | "}" => *cond_depth = cond_depth.saturating_sub(1),
                _ => {}
            }
            words.remove(0);
        } else if OPAQUE_KEYWORDS.contains(&t.text.as_str()) {
            // for/select/case は本体が条件付き。function/coproc は本体 (`{ ... }`) が
            // 後から (呼び出し時に) 実行されるので、本体の cd は定義位置では適用しない。
            // 関数・coproc の本体は何をするか分からないので、以降の cwd / env も不明にする。
            *cond_depth += 1;
            if matches!(t.text.as_str(), "function" | "coproc") {
                poison_cwd(state, "関数定義・coproc の後");
                poison_env(state, "関数定義・coproc の後");
            }
            undet = Some(format!("予約語 {} で始まるコマンド", t.text));
            break;
        } else {
            break;
        }
    }
    if words.is_empty() {
        return;
    }

    // 先頭の `VAR=val` 代入。
    let mut assigns: Vec<(String, String, bool)> = Vec::new();
    if undet.is_none() {
        while let Some(t) = words.first() {
            if !is_assignment(&t.text) {
                break;
            }
            assigns.push(split_assignment(t));
            words.remove(0);
        }
    }

    let mut poison_all = false;
    if undet.is_none() && words.is_empty() {
        undet = Some("代入のみのセグメントでコマンド語が無い".to_string());
        poison_env(state, "代入のみのセグメントがある");
    }

    // wrapper 剥離 (env / command / builtin)。
    while undet.is_none() {
        let Some(first) = words.first() else { break };
        if first.expanded {
            undet = Some("コマンド語が実行時展開".to_string());
            poison_all = true;
            break;
        }
        match basename(&first.text) {
            "env" => {
                let mut i = 1;
                let mut found: Vec<(String, String, bool)> = Vec::new();
                let mut opt = false;
                while let Some(t) = words.get(i) {
                    if !t.quoted && t.text == "--" {
                        i += 1;
                        break;
                    }
                    if is_assignment(&t.text) {
                        found.push(split_assignment(t));
                        i += 1;
                    } else if t.text.starts_with('-') && t.text.len() > 1 {
                        opt = true;
                        break;
                    } else {
                        break;
                    }
                }
                if opt {
                    undet = Some("env のオプションは未対応".to_string());
                    poison_env(state, "env のオプションがある");
                } else if i < words.len() {
                    assigns.extend(found);
                    words.drain(..i);
                    wrapped = true;
                } else {
                    break;
                }
            }
            "command" | "builtin" => match words.get(1) {
                Some(n) if !n.text.starts_with('-') => {
                    words.remove(0);
                    wrapped = true;
                }
                _ => break,
            },
            _ => break,
        }
    }

    // シェル包みは中身を解析し、中身のセグメントを返す。
    let mut inner: Option<Vec<SegmentFacts>> = None;
    let mut is_eval = false;
    if undet.is_none() {
        if let Some(first) = words.first() {
            let name = basename(&first.text);
            let script = if SHELLS.contains(&name) {
                match shell_form(&words) {
                    ShellForm::NotC => None,
                    ShellForm::Script(s) => Some(Ok(s)),
                    ShellForm::Undet(w) => Some(Err(w)),
                }
            } else if name == "eval" {
                is_eval = true;
                if words.iter().skip(1).any(|t| t.expanded) {
                    Some(Err("eval の引数が実行時展開".to_string()))
                } else {
                    let s: Vec<&str> = words.iter().skip(1).map(|t| t.text.as_str()).collect();
                    Some(Ok(s.join(" ")))
                }
            } else {
                None
            };
            match script {
                None => {}
                Some(Err(why)) => undet = Some(why),
                Some(Ok(text)) => {
                    let mut inner_state = State {
                        cwd: state.cwd.clone(),
                        env: env_with(&state.env, &assigns),
                    };
                    match run(&text, &mut inner_state, depth + 1) {
                        Ok(v) => inner = Some(v),
                        Err(why) => undet = Some(why),
                    }
                }
            }
        }
    }
    if is_eval {
        // eval は現シェルで実行されるので、中身の cd / 代入が外へ漏れる。
        poison_cwd(state, "eval の後");
        poison_env(state, "eval の後");
    }
    if let Some(v) = inner {
        out.extend(v);
        return;
    }

    let cwd = state.cwd.clone();
    let env = env_with(&state.env, &assigns);
    let (argv, tool) = if let Some(why) = &undet {
        (
            Determination::undetermined(why.clone()),
            Determination::undetermined(why.clone()),
        )
    } else {
        let argv = if words.iter().any(|t| t.expanded) {
            Determination::undetermined("argv に実行時展開を含む語がある")
        } else {
            Determination::Known(words.iter().map(|t| t.text.clone()).collect::<Vec<_>>())
        };
        let tool = match words.first().map(|t| basename(&t.text)) {
            Some(n) if !n.is_empty() => Determination::Known(n.to_string()),
            _ => Determination::undetermined("コマンド語の basename が空"),
        };
        (argv, tool)
    };
    out.push(SegmentFacts {
        argv,
        tool,
        cwd,
        env,
    });

    if poison_all {
        poison_cwd(state, "コマンド語が実行時展開のセグメントの後");
        poison_env(state, "コマンド語が実行時展開のセグメントの後");
        return;
    }
    if undet.is_some() {
        return;
    }

    // このセグメントが状態に与える効果。
    let clean_before = match before {
        Sep::Start | Sep::Semi => true,
        Sep::And => was_applied,
        Sep::Or | Sep::Pipe | Sep::Bg => false,
    };
    let clean = clean_before && *cond_depth == 0 && matches!(after, Sep::Semi | Sep::And);
    let name = words
        .first()
        .map(|t| basename(&t.text).to_string())
        .unwrap_or_default();
    let args = words.get(1..).unwrap_or(&[]);
    // 許可リスト: 予約語・wrapper・先頭代入の付いていない単純コマンドだけが状態を
    // Known のまま伝えてよい。それ以外の形で cd / export を含むなら以降を不明にする。
    let plain = clean && !stripped && !wrapped && assigns.is_empty();
    match name.as_str() {
        "cd" => {
            if plain {
                let next = cd_target(&state.cwd, args);
                if matches!(next, Determination::Known(_)) {
                    *prev_applied = true;
                }
                state.cwd = next;
            } else {
                poison_cwd(state, "許可形でない cd");
            }
        }
        "export" => {
            let tracked = plain
                && !args.is_empty()
                && args.iter().all(|t| !t.expanded && is_assignment(&t.text));
            if tracked {
                let add: Vec<(String, String, bool)> = args.iter().map(split_assignment).collect();
                state.env = env_with(&state.env, &add);
                *prev_applied = true;
            } else {
                poison_env(state, "追跡できない export");
            }
        }
        other => {
            // 実行を別コマンドへ委ねる包み (exec/sudo/nohup 等) の引数に cd 等の
            // 状態変更語があれば、形を解釈せず不明にする。
            if WRAPPER_CMDS.contains(&other) {
                if args
                    .iter()
                    .any(|t| t.expanded || CWD_WORDS.contains(&t.text.as_str()))
                {
                    poison_cwd(state, "wrapper 経由で cwd を変えうる");
                }
                if args
                    .iter()
                    .any(|t| t.expanded || ENV_WORDS.contains(&t.text.as_str()))
                {
                    poison_env(state, "wrapper 経由で環境を変えうる");
                }
            }
            if CWD_POISON.contains(&other) {
                poison_cwd(state, "cwd を変えうるコマンドの後");
            }
            if ENV_POISON.contains(&other)
                || (other == "printf" && args.iter().any(|t| t.expanded || t.text == "-v"))
            {
                poison_env(state, "環境を変えうるコマンドの後");
            }
        }
    }
}

fn cd_target(base: &Determination<Cwd>, args: &[Tok]) -> Determination<Cwd> {
    let mut i = 0;
    while let Some(t) = args.get(i) {
        if !t.expanded && matches!(t.text.as_str(), "-L" | "-P") {
            i += 1;
        } else if !t.expanded && t.text == "--" {
            i += 1;
            break;
        } else {
            break;
        }
    }
    let rest = args.get(i..).unwrap_or(&[]);
    let [t] = rest else {
        return Determination::undetermined("cd の引数が 0 個または複数ある");
    };
    if t.expanded {
        return Determination::undetermined("cd 先が実行時展開");
    }
    if t.text == "-" || t.text.is_empty() {
        return Determination::undetermined("cd 先が直前のディレクトリまたは空");
    }
    if t.text.starts_with('/') {
        return Determination::Known(Cwd::Dir(normalize(&t.text)));
    }
    // 相対パスは CDPATH (継承した環境変数) で移動先が変わりうる。CDPATH を使わない
    // `./` `../` 始まり (と `.` `..` 単体) だけを確定パスとして追う。
    let explicit_relative =
        t.text == "." || t.text == ".." || t.text.starts_with("./") || t.text.starts_with("../");
    if !explicit_relative {
        return Determination::undetermined("相対 cd は CDPATH で移動先が変わりうる");
    }
    match base {
        Determination::Undetermined(_) => base.clone(),
        Determination::Known(Cwd::Inherited) => Determination::Known(Cwd::Dir(normalize(&t.text))),
        Determination::Known(Cwd::Dir(d)) => {
            Determination::Known(Cwd::Dir(normalize(&format!("{d}/{}", t.text))))
        }
    }
}

/// 字句的に `.` / `..` / 重複スラッシュを畳む (symlink は解決しない)。
fn normalize(path: &str) -> String {
    let abs = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(l) if *l != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if abs {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}
