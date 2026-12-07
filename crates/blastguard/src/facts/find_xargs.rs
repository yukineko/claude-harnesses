//! `find` / `xargs` の事実 (find-xargs-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/find_xargs.rs`。ラッパー・シェル文字列の
//! 展開後のセグメントごと、そのセグメントの `Ctx` = 場所モデル・cwd を使う) が行う。
//! `-exec` の payload / `xargs` が実行する内側のコマンドは別のコマンド行なので、
//! 再解析した結果 (`clear` / `ask` / `deny` の語と理由文) を事実として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/find_xargs.toml`。

/// `exec.payload` の語: 再解析した内側のコマンドが何も制限しなかった。
pub const PAYLOAD_CLEAR: &str = "clear";
/// `exec.payload` の語: 内側のコマンドが確認 (または判定不能) に解決した。
pub const PAYLOAD_ASK: &str = "ask";
/// `exec.payload` の語: 内側のコマンドが拒否に解決した。
pub const PAYLOAD_DENY: &str = "deny";

/// 呼び出し点 (`xargs.site`): `find` 自身。
pub const SITE_FIND: &str = "find";
/// 呼び出し点 (`xargs.site`): `xargs` が実行する内側のコマンド。
pub const SITE_PAYLOAD: &str = "payload";
/// 呼び出し点 (`xargs.site`): パイプで `xargs rm` に渡る上流の出力。
pub const SITE_FEED: &str = "feed";

/// `xargs.feed_classes` に載る語: 渡るパスがシステムディレクトリにある。
pub const FEED_SYSTEM: &str = "system";
/// `xargs.feed_classes` に載る語: 渡るものがコマンド行から確定できない。
pub const FEED_UNDETERMINED: &str = "undetermined";

/// 1 つの `find` / `xargs` 呼び出しの facts。
#[derive(Debug, Clone)]
pub struct FindXargsFacts {
    /// `"find"` または `"xargs"`。
    pub tool: &'static str,
    /// 呼び出し点 (`SITE_*`)。
    pub site: &'static str,
    /// `find` が `-delete` を持つ。
    pub delete: bool,
    /// `find` の全探索 root が safe root の中に確定している。
    pub confined: bool,
    /// `find -delete` の root がシステム / ホームそのものを指す。
    pub system_harm: bool,
    /// `-exec` / `-ok` 系の command word が `rm`。
    pub exec_rm: bool,
    /// `-exec` / `-ok` 系の command word がシェル。
    pub exec_shell: bool,
    /// `-exec` / `-ok` 系の command word が find のマッチ置換子 `{}` を含む (backlog 0a6e0148)。
    pub exec_program_from_match: bool,
    /// `-fprint` / `-fprint0` / `-fprintf` / `-fls` の出力先がシステム / ホーム側のパス。
    pub write_system: bool,
    /// 閉じ込め先の root (`confined` のときだけ。理由文用)。
    pub confined_root: String,
    /// 探索 root を空白で連結したもの (`confined` のときだけ。理由文用)。
    pub roots: String,
    /// 再解析した内側のコマンドの語 (`PAYLOAD_*`)。再解析が無ければ `clear`。
    pub payload: &'static str,
    /// `payload` が `ask` / `deny` のときの理由文 (理由文用)。
    pub payload_reason: String,
    /// 内側のコマンドを再結合で読んだが語区切りが失われた (Allow が Ask になる)。
    pub separators_lost: bool,
    /// 渡るものの分類の和集合 (`FEED_*`)。
    pub feed_classes: Vec<String>,
    /// `feed_classes` の理由文 (理由文用)。
    pub detail: String,
    /// `parallel` の行を読めない理由の語 (`parallel_ask::*`)。読めたときは空。
    /// 立っているときは `tool` が `"parallel"` で、`payload` は `clear` のまま。
    pub parallel_ask: &'static str,
}

/// `parallel_ask` に載る語: `parallel` の行を読めない理由 (1 語 = 1 つの理由)。
/// 結論 (Ask) と理由文は `rules/find_xargs.toml` の `parallel-*-ask` が持つ。
pub mod parallel_ask {
    pub const UNSPLITTABLE: &str = "unsplittable";
    pub const UNMODELLED_OPTION: &str = "unmodelled_option";
    pub const PERL_REPLACEMENT: &str = "perl_replacement";
    pub const RETRY_FAILED: &str = "retry_failed";
    pub const HEADER_UNREADABLE: &str = "header_unreadable";
    pub const CSV_QUOTED: &str = "csv_quoted";
    pub const UNCOMBINABLE_SOURCES: &str = "uncombinable_sources";
    pub const COLSEP_REGEX: &str = "colsep_regex";
    pub const PERL_OPTION_VALUE: &str = "perl_option_value";
    pub const LIMIT_SHELL: &str = "limit_shell";
    pub const COMPRESS_PROGRAM: &str = "compress_program";
    pub const HOME_OUTPUT: &str = "home_output";
    pub const WD_SYSTEM_DIR: &str = "wd_system_dir";
    pub const NO_COMMAND_UNKNOWN_INPUT: &str = "no_command_unknown_input";
    pub const PROGRAM_FROM_INPUT: &str = "program_from_input";
    pub const INPUT_AS_CODE: &str = "input_as_code";
    pub const REMOVE_FILE_LISTED: &str = "remove_file_listed";
    pub const PLUS_CUT: &str = "plus_cut";
}

impl FindXargsFacts {
    /// `parallel` の行を読めない理由 (`parallel_ask::*`) を載せる。呼び出し点の語は
    /// `parallel` になる (内側のコマンドの判定とは別の経路)。
    pub fn set_parallel_ask(&mut self, kind: &'static str) {
        self.tool = "parallel";
        self.parallel_ask = kind;
    }

    /// `set_parallel_ask` を取り消す (別の理由がより先に決まっていた場合)。
    pub fn clear_parallel_ask(&mut self) {
        self.tool = "xargs";
        self.parallel_ask = "";
    }

    /// 何も見つかっていない facts。
    pub fn new(tool: &'static str, site: &'static str) -> Self {
        FindXargsFacts {
            tool,
            site,
            delete: false,
            confined: false,
            system_harm: false,
            exec_rm: false,
            exec_shell: false,
            exec_program_from_match: false,
            write_system: false,
            confined_root: String::new(),
            roots: String::new(),
            payload: PAYLOAD_CLEAR,
            payload_reason: String::new(),
            separators_lost: false,
            feed_classes: Vec::new(),
            detail: String::new(),
            parallel_ask: "",
        }
    }

    /// 再解析した内側のコマンドの結果を語 (`PAYLOAD_*`) と理由文として載せる。
    /// 語への変換は呼び出し側が行う (この層は結論の型に依存しない)。
    pub fn set_payload(&mut self, word: &'static str, reason: String) {
        self.payload = word;
        self.payload_reason = reason;
    }
}
