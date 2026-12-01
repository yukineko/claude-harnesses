//! `find` / `xargs` の事実 (find-xargs-migrate, spec §4)。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/find_xargs.rs`。ラッパー・シェル文字列の
//! 展開後のセグメントごと、そのセグメントの `Ctx` = 場所モデル・cwd を使う) が行う。
//! `-exec` の payload / `xargs` が実行する内側のコマンドは別のコマンド行なので、
//! 再解析した結果 (`clear` / `ask` / `deny` の語と理由文) を事実として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/find_xargs.toml`。

use crate::model::Decision;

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
}

impl FindXargsFacts {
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
            confined_root: String::new(),
            roots: String::new(),
            payload: PAYLOAD_CLEAR,
            payload_reason: String::new(),
            separators_lost: false,
            feed_classes: Vec::new(),
            detail: String::new(),
        }
    }

    /// 再解析した内側のコマンドの判定を語と理由文として載せる。
    pub fn set_payload(&mut self, inner: &Decision) {
        match inner {
            Decision::Allow => {
                self.payload = PAYLOAD_CLEAR;
                self.payload_reason.clear();
            }
            Decision::Ask(why) => {
                self.payload = PAYLOAD_ASK;
                self.payload_reason = why.clone();
            }
            Decision::Deny(why) => {
                self.payload = PAYLOAD_DENY;
                self.payload_reason = why.clone();
            }
        }
    }
}
