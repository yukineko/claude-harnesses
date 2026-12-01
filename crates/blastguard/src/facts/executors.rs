//! 実行系コマンド (executors) の事実 (executors-migrate, spec §4)。
//!
//! awk の `system()` / パイプ、git の `-c` / `--config-env` が実行するコマンド行、
//! 環境変数 (`GIT_PAGER` / `PAGER` / `LD_PRELOAD` 等) の値が実行するコマンド行、
//! `env -S` が組み立てるコマンド行 — 「渡された文字列を実行する」呼び出し点ごとの facts。
//!
//! 型だけを置く。抽出は呼び出し点 (`detect/executors.rs`。ラッパー・シェル文字列の展開後の
//! セグメントごと、そのセグメントの `Ctx` を使う) が行う。実行される文字列は別のコマンド行
//! なので、再解析した結果を語 (`PAYLOAD_*`) と理由文として載せ、呼び出し点自身が観測した
//! 「実行内容が実行時にしか決まらない」類いは分類語 (`CLASS_*`) として載せる。
//! ここは事実を持つだけで、遮断・確認などの結論は持たない。結論は `rules/executors.toml`。

/// `exec.payload` の語: 再解析した内容が何も制限しなかった (再解析が無い場合もここ)。
pub const PAYLOAD_CLEAR: &str = "clear";
/// `exec.payload` の語: 内容が確認 (または判定不能) に解決した。
pub const PAYLOAD_ASK: &str = "ask";
/// `exec.payload` の語: 内容が拒否に解決した。
pub const PAYLOAD_DENY: &str = "deny";

/// 呼び出し点 (`exec.site`): awk のプログラム。
pub const SITE_AWK: &str = "awk-program";
/// 呼び出し点 (`exec.site`): git の `-c` / `--config-env`。
pub const SITE_GIT_CONFIG: &str = "git-config";
/// 呼び出し点 (`exec.site`): 環境変数の値 (コマンド行として実行される変数・読み込み系・
/// `GIT_CONFIG_*`)。
pub const SITE_ENV_VAR: &str = "env-var";
/// 呼び出し点 (`exec.site`): `env -S` / `--split-string`。
pub const SITE_ENV_SPLIT: &str = "env-split";

/// `exec.classes` の語: awk が実行するコマンドがプログラム中の計算結果で、リテラルで
/// コマンド行に現れない。
pub const CLASS_COMPUTED_COMMAND: &str = "computed-command";
/// `exec.classes` の語: コマンド値を持つ変数が、このコマンド行では代入されずに
/// export だけされている (値がコマンド行に無い)。
pub const CLASS_EXPORTED_UNASSIGNED: &str = "exported-unassigned";
/// `exec.classes` の語: `GIT_CONFIG_KEY_<n>` が 1 つのリテラルに解決できない。
pub const CLASS_CONFIG_KEY_UNRESOLVED: &str = "config-key-unresolved";
/// `exec.classes` の語: `GIT_CONFIG_VALUE_<n>` に対応する `GIT_CONFIG_KEY_<n>` がこの
/// コマンド行に無い。
pub const CLASS_CONFIG_VALUE_ORPHAN: &str = "config-value-orphan";
/// `exec.classes` の語: `env -S` のオペランドから env が組み立てるコマンド行を確定できない。
pub const CLASS_SPLIT_UNRESOLVABLE: &str = "split-unresolvable";

/// 1 つの executor 呼び出し点の facts。
#[derive(Debug, Clone)]
pub struct ExecutorsFacts {
    /// `"awk"` / `"git"` / `"env"`。
    pub tool: &'static str,
    /// 呼び出し点 (`SITE_*`)。
    pub site: &'static str,
    /// 実行される文字列を再解析した結果の語 (`PAYLOAD_*`)。複数あれば最も強いもの。
    pub payload: &'static str,
    /// `payload` が `ask` / `deny` のときの理由文 (理由文用)。
    pub payload_reason: String,
    /// 呼び出し点自身が観測した分類 (`CLASS_*`)。
    pub classes: Vec<String>,
    /// 最初に観測した分類の理由文 (理由文用)。
    pub detail: String,
}

impl ExecutorsFacts {
    /// 何も見つかっていない facts。
    pub fn new(tool: &'static str, site: &'static str) -> Self {
        ExecutorsFacts {
            tool,
            site,
            payload: PAYLOAD_CLEAR,
            payload_reason: String::new(),
            classes: Vec::new(),
            detail: String::new(),
        }
    }

    /// 再解析した結果を載せる。より強い語 (deny > ask > clear) だけが残る。同じ強さでは
    /// 先に載せたものを残す。語への変換は呼び出し側が行う (この層は結論の型に依存しない)。
    pub fn note_payload(&mut self, word: &'static str, reason: String) {
        fn rank(w: &str) -> u8 {
            match w {
                PAYLOAD_DENY => 2,
                PAYLOAD_ASK => 1,
                _ => 0,
            }
        }
        if rank(word) > rank(self.payload) {
            self.payload = word;
            self.payload_reason = reason;
        }
    }

    /// 呼び出し点自身が観測した分類を載せる。
    pub fn note_class(&mut self, class: &'static str, detail: String) {
        if self.classes.is_empty() {
            self.detail = detail;
        }
        if !self.classes.iter().any(|c| c == class) {
            self.classes.push(class.to_string());
        }
    }

    /// 再解析の結果が既に拒否の語か。
    pub fn payload_refused(&self) -> bool {
        self.payload == PAYLOAD_DENY
    }
}
