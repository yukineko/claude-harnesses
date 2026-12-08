# blastguard の指針 — Deny の基準は「システムに害があるかもしれない」ひとつだけ

最上位の判断基準。他の blastguard 仕様（`blastguard.md`、`blastguard-declarative-rules.md`、
`blastguard-family-catalog.md` 等）や過去の裁定と食い違う場合は**この文書が優先**する。
（ユーザー裁定 2026-12-08。経緯は末尾。）

## 1. 基準

> **システムに害がある、かもしれない、なら Deny。それ以外は Allow。**

- **Allow が既定**である。rm・書き込み・未知のコマンドを禁止したいわけではない。
  むしろ Allow にしたい。
- **Deny する理由はただひとつ**: そのコマンドが **system harm の対象（§2）に到達しうる**こと。
  - 到達が**確定**している → Deny。
  - 到達を**排除できない**（静的に解決できず、§2 に届く可能性が残る）→ ~~Deny~~
    **Allow**（2026-12-08 の使命フィルタ裁定で撤回。判定不能は Deny の根拠にならない。
    下の「使命フィルタ」節。Deny は「判定できる範囲で破壊」のものだけ）。
  - 到達しないことを**示せる** → Allow。対象が完全に確定していなくてもよい
    （例: 自分の worktree / スクラッチの中に閉じた相対パス）。
- **Ask は使わない。** 判定は Allow か Deny のどちらかで返す。Ask は使命フィルタ
  （`src/mission.rs`）が必ず Deny か Allow に解決する（KEEP なら Deny、それ以外は Allow）。
  hook payload が読めない場合・内部エラー・panic は Deny（hook 自身の故障。下記）。

### 品質の基準

**基準を満たせないから広く guard する、は品質が悪い。** Deny を増やして安全側に寄せるのではなく、
**解決できる範囲を広げて「かもしれない」を減らす**ことで品質を上げる。

- 静的に解決できるものは解決してから判定する（`/tmp` → `/private/tmp` の別名、
  `ln --sym` 等の省略オプション、`--opt={a,b}` のブレース展開、同一コマンド内の `cd`・symlink、
  変数の静的値など）。
- 「害の可能性」を理由にした Deny は、§2 のどのクラスに届きうるかを**理由文に明示**する。
  明示できない Deny は基準に対応していないので削除対象である。

## 2. system harm の対象（列挙。ここに無いものは害ではない）

| クラス | 例 |
|---|---|
| システムディレクトリ | `/`、`/etc`、`/usr`、`/bin`、`/sbin`、`/System`、`/Library`、`/var`（スクラッチを除く）、`/dev`（`/dev/null`・`/dev/stdout`・`/dev/stderr`・`/dev/stdin`・`/dev/tty`・`/dev/fd/*` を除く） |
| ホームの Claude 設定 | `~/.claude/**`（settings、plugins cache、projects の transcript 等） |
| 保護された gate / config | ハーネスの gate・hook・ルール定義（`crates/blastguard/rules/` 等）、`.claude/settings*.json`、`.githooks/` |
| シェル初期化ファイル | `~/.zshrc`、`~/.bashrc`、`~/.profile` 等 |
| git の実行系設定 | `.git/hooks/**`、`.git/config` |

**害ではない（Allow）もの** — 明示しておく:

- **main 作業ツリーの破壊**（main での `rm -rf src`、main を対象にした `git worktree remove` 等）。
  system harm ではない。main を編集しない規律は pre-commit の `check-worktree-isolation.py` が担う。
  （2026-12-08「main 作業ツリーへの未知の書き込みは Deny」は撤回。）
- 自分の worktree・スクラッチ・その他リポジトリ外の一般パスへの rm / 書き込み
  （範囲を絞った rm を含む）。
- `git checkout -- <path>`、`git reset --hard`、`git stash` 等の作業ツリー操作
  （対象が §2 に届かない限り）。
- `gh` の変更系（`gh workflow run` 等）。GHA を明示依頼なしに動かさないのは運用規範であって
  blastguard の判定ではない。
- `$VAR` / `$(...)` を含む形（安全な形の中にある限り。§3）。
- `.` / `source`、interpreter の実行（`python3 file.py`、`python3 -m pytest` 等）。

## 3. 対象が確定しないときの到達判定

| 形 | 判定 |
|---|---|
| 安全な形（単純コマンド、`cd <literal> &&`、`&&` 連鎖、純粋な reader へのパイプ）の中の `$VAR` / `$(...)` | 展開後の値が §2 に届きうる位置（rm・書き込みの対象）に無ければ Allow |
| 安全な形の外（subshell、関数定義、brace group、未展開のブレース、eval 類） | §2 に届く可能性を排除できないので Deny |
| `eval "..."` | 中身を解決できず、書き込み・削除を含みうる → Deny |
| interpreter のプログラム文字列（`python3 -c`、`awk`、`ruby -e`、`node -e` 等） | **文字列を字面のまま検査**し、§2 のパスが含まれていれば Deny。構文解析はしない（2026-12-08 裁定） |
| heredoc・引用文字列の中のテキスト | データとして扱い、判定しない（上の interpreter 文字列を除く） |
| symlink・`/tmp` の別名・`..` | 解決してから判定する。解決できず §2 に届きうるなら Deny |
| glob | 展開範囲が §2 に掛かりうるなら Deny |

## 4. 運用

- **ルールは §2 のクラスに対応付ける。** 各 Deny ルール（`rules/*.toml` の rule id、
  `src/detect/` の判定）は、どのクラスに到達しうるから Deny なのかを持つ。
  対応付けられないルールは削除する（「ルールを正しくする以上に不要なルールを捨てる」）。
- **テストはクラスごとにコントロールを持つ。** 害のクラスごとに Deny、害でない形ごとに Allow を
  1 本ずつ assert する。Deny を期待する旧テストのうち §2 に対応しないものは削除・再アンカーする
  （test-weakening trailer にこの文書を理由として書く）。
- **新しい Deny を足すとき**は、§2 のどのクラスに届きうるかを先に書く。書けないなら足さない。

## 経緯（ユーザー裁定 2026-12-08、逐語）

- 「ルールをただしくする以上に不要なルールを捨てる」
- 「safe forms は残し、$ を安全な形に加える」
- 「askはつかわないallowとする。」
- 「2は検査する」（interpreter 文字列の字面検査）、「3はallowのままとする」（範囲を絞った rm）
- 「rmを禁止にしたいわけはない、むしろallowにしたい、ただしシステムに害があるものだけをdenyしたい。
  そこの基準が達成できずguardだけする、品質がわるい」
- 判定不能（`/tmp` の別名、同一コマンド内の symlink、eval の中）は Deny、main 作業ツリーの破壊は Allow
- 「システムに害がある、かもしれない、ならdeny、明晰にするようにしないといけない」
- 「blastguardの指針として記録、記述しておいて」

実装の現状（2026-12-08 時点）: main の blastguard は旧挙動のまま。指針への移行作業はブランチ
`wip/blastguard-discard-20261208` と intake 24cf39a3 / acbbc01f / 223f1998 / d817be98 で進める。

## 5. 追補: Bash の編集と git の裁定（ユーザー裁定 2026-12-08）と実装の対応

逐語:

- 「bashの編集の実行拒否がblastguardにあるなら、そのルールは廃止せよ。Editにやらせるとかのふりかえはやめて」
- 「gitで守るべきはmainだけであり、それはmergeとpushができればいい。branchについてはユーザの指示があればallow。worktreeの操作は常にallow」
- 「PermissionのAskは根絶が目標」

実装の対応（`crates/blastguard`。測定: `cargo test -p blastguard --test bash_edit_and_git_ruling_red_20261208`）:

| 裁定 | 実装 |
|---|---|
| Bash の書き込みを Edit/Write ツールと同水準にする（害は system・保護パス・main tree だけ） | 切り詰め redirect（`src/detect.rs`）と `tee`（`rules/tee.toml` の `tee-main-tree`、`src/detect/tee.rs`）は、linked worktree から見て main checkout に物理的に入るターゲットを Deny（`main_tree::refusal`、Write/Edit と同じ判定）。system・保護パスの判定は従来のまま先に走る。それ以外は、既存ファイルか・git が旧バイトを持つか・誰の tree かを理由にしない（旧: 「destroys the file's current contents」の Deny）。存在の有無・着地点が判定できないターゲットは Deny（§1「到達を排除できない」） |
| 「Use the Edit tool」への誘導をしない | Bash 編集「だから」の Deny を撤去し、redirect / tee の reason に誘導は無い。残っている文面（削除対象の別件）: `src/subagent_rewrite.rs` の型 B ヒント（「Use the Edit tool …」）は、型 B（`cat > F <<EOF … EOF` + `python3 F`）が下の行のとおり Allow になったため、この形では発火しなくなったがコードは残っている。`rules/pipeline_overlay.toml` の `rewrite literally or use the Edit tool` は Ask を Deny に倒す一般オーバーレイの定型文で、編集拒否のルールではない |
| helper script を書いて python で実行する複合 | `src/detect/ast/b5.rs` の written-then-run: 同じ行で全文が確定する python ファイルを書いてから `python3 FILE` で走らせる形は、本文を `python3 - <<EOF` として §3 の字面検査にかける。書き手と実行は `&&` だけでなく改行・`;` でもよい（shell 実行側は従来どおり `&&` のみ）。本文が確定しない・他言語（perl/ruby/node）は従来どおり判定不能 |
| main ブランチを壊す操作は Deny | `src/detect/git_call.rs` の `main_ref_refusal`: `git branch -d/-D/--delete main`、`git branch -m/-M main …`（`-M x main` で main を上書きする形を含む）、`git branch -f main …`、`git update-ref -d refs/heads/main` を main/subagent どちらの payload でも Deny。force-push main は従来の `rules/git.toml` の push 規則。それ以外の branch・worktree 操作にこの規則は掛からない |
| scratchpad 内の削除、symlink 本体の `rm` | `deletion::judge_operand` は自 session の scratchpad（`SafeRoots::in_session_scratchpad`）の内側を Allow（git work tree でも scratch）。`main_tree::refusal` の `rm` 経路は最終成分が symlink のときリンク自体を判定する（`rm m` は target を辿らない）。confined な `git clean -f -d/-x` は Allow |
| Ask を使わない | 安全 root に収まる truncate などの shape 規則（`shape_deny_or_confined_ask`）は Ask ではなく Allow。`truncate -c/--no-create` は Table B のフラグに追加（`src/detect/ast/SUBSET.md`） |

実装が裁定に届いていない点（この文書は実装を裁定に寄せる途中経過を含む。食い違いを隠さない）:

- `rm` の confined（安全 root 内の再帰 rm）は依然として Ask（`rules/rm.toml` の `rm-confined-ask`）。テストの fixture 較正（`tests/support/neutral_base.rs`）がこの Ask を前提にしているので、Allow への変更は fixture 較正の再設計とセットで行う。
- 追記 redirect（`>>`）の main tree 判定は、この裁定では変えていない。
- `git push --force` の main 以外の ref は従来の規則のまま（この裁定の対象は main のみ）。

## 使命フィルタ（ユーザー裁定 2026-12-08）

裁定（逐語）:「blastguardのミッションはシステムを破壊しない、repoはmainを破壊しないことで、
他は許可するし、他のことはしない。この原則からはずれてルールをもちだしているところは不具合」
「判定できる範囲で破壊であるなら止めてもいいが、そうでないなら許可するしユーザの指示で削除するならallowにする」
「PermissionのAskは根絶が目標」

実装: 判定パイプラインの最終出力の直前（`src/main.rs` の `run()`、learned overlay の前）に
`blastguard::mission::apply` を 1 段入れる。最終 decision が Deny / Ask のとき、その verdict を
出したルール id（`rules/*.toml` の `[[rule]]` id。描画後の reason からプロセス内の対応表で逆引きし、
ラッパー reason に引用された内側ルールも拾う）が **`src/mission.rs` の `KEEP` 配列**にあれば Deny、
なければ **Allow**。

- **KEEP の場所と原則**: `src/mission.rs` の `KEEP`（各 id に `System` / `Protected` / `Main` を付記）。
  system = デバイス・host 電源・crontab・system パス・ホーム資産、protected = gate/config
  ファイル（hooks・settings・`.git` 実行系 config）、main = main への force/delete/`+refspec` push
  （宛先 ref が main のときだけ）、main ブランチ ref の削除/改名（`main_ref_refusal`）、main checkout の
  再帰・glob・ディレクトリ削除（`rm-main-tree`）、main の `.git/` 内への書き込み。
  Rust 側で組み立てる reason は `KEEP_SRC_REASON_PREFIXES` と system-harm 印で判定する。
- **Ask は存在しない**: Ask は必ず Deny か Allow に解決する。KEEP 外の Ask は Allow。
- **判定不能は Allow、hook の故障は Deny**: analysis limit は hook の故障ではなく KEEP 外なので Allow
  （未知構文・`$` 展開は下の「安全形の allowlist」で前段 Deny、2026-12-08 裁定・225d0cdf）。payload が読めない（`overlay-payload-unreadable`）・内部エラー
  （`overlay-internal-error`）・ルール読込失敗・panic（exit 2）は hook 自身の故障なので Deny
  （`Principle::Internal`）。
- **【現在停止中】** 下記の安全形 allowlist は `mission::SAFE_SHAPE_ENFORCED = false` で**適用を停止**している
  （ユーザー裁定 2026-12-08「最適化するまで動かないのも大問題」: 0.2.1539 が全セッションの日常作業を止めたため）。
  現在の判定は使命フィルタ（system / 保護パス / main / 内部エラーだけ Deny）のみ。下の記述は再開時の仕様であり、
  再開前に「表にない語は Allow」「sudo/timeout は Allow」「permissions.allow に一致するコマンドは止めない」を反映する。
- **安全形の allowlist（backlog 225d0cdf, 裁定 2026-12-08 +「コマンド語 allowlist」）**: 「複雑なものは
  deny。その上で安全が保証されているものはできるだけallow」「安全を保証するためにblastguardを複雑にしすぎない」
  「認めることで派生するものが大量にでてつぶせないくらいならDenyにすべき」。`src/safe_shape.rs`
  （`mission::apply` が Allow に解決した Bash コマンドに適用）は**拒否専用**で、複雑な形を解析して通す
  ロジックは持たない。方針は「危険語の denylist ではなく allowlist」だが、**現状は一部に denylist が残る**
  （git の `EXEC_LONG`・短いオプション判定、find / cargo / rg / sort / gh の個別 deny。下の「既知の穴」参照）。
  - 構文の allowlist: リテラル語の単純コマンド / クォートされたリテラル / `cd <literal> &&` 前置 /
    `&&` 連鎖 / パイプ / リテラルの redirect（`2>&1` 含む）/ delimiter をクォートした heredoc / glob。
    Deny = `$` 展開全般（`"..."` 内も）・バッククォート・`{}`・`( )`・`;`・`||`・`&`・改行区切りリスト・
    `#` コメント・クォートなし heredoc・コマンド語にクォートや `\` を含む形・未終端のクォート/heredoc。
  - コマンド語の allowlist: 各単純コマンドの最初の語は、(a) `src/safe_shape.rs` の静的表 `ALLOW`
    （任意の引数で安全な語。basename で判定。ls / cargo / condukt など）、(b) 語ごとの小さな許可表
    `judge_tool` を持つ語 `TOOLS`（git sed awk tar make find npm pnpm cargo rg sort gh。**表にないサブコマンド・
    オプション・略記・まとめ書きは Deny** を目標とする。ただし git の一部と find/cargo/rg/sort/gh は個別 deny のまま）、
    (c) インタプリタ（bash sh zsh dash ksh fish / python* / perl ruby node）で**最初の引数がスクリプト
    ファイル**のもの（`-` で始まる語が来た時点で Deny。例外は python の `-I` と
    `-m pytest|unittest|json.tool|py_compile`。引数なし=stdin の heredoc/パイプも Deny）、(d) `..` を含まない
    相対パス（`./x.sh` `scripts/x.sh`）のいずれか。それ以外（`eval source . alias exec env xargs sudo time
    command`・制御構文・未知のツール・`..` で外へ出るコマンド語）は Deny。絶対パスのコマンド語は basename
    で (a)〜(c) を引く（所在ディレクトリは見ない。下の「既知の穴」参照）。
  - 代入の前置は名前で選んだ `LC_ALL LANG RUST_BACKTRACE RUST_LOG NO_COLOR CARGO_TERM_COLOR` だけ Allow、
    それ以外の `NAME=` は Deny。
  - `TOOLS` の許可表: git はサブコマンド allowlist（`GIT_SUB`。submodule/bisect/filter-branch/
    difftool/send-email/hook・別名は Deny。`-C <dir>` 以外のグローバルオプションは Deny、`config` は
    `--get*`/`--list` のみ、`rebase -x/-i/--exec`・`clone -u`・`grep -O`・`--upload-pack`/`--receive-pack`/
    `--exec` とその略記は Deny）。sed は `-n -E -i` と単一の `Np` / `N,Mp` / `s/a/b/[gIp]` のみ（長い
    オプション・`-e`/`-f` は Deny）。awk は `-F`/`-v` のみで、プログラムに `system | getline @ >` を含めば
    Deny。tar は `-t/-x/-c` + `f v z j J` の短いフラグ・`-C <dir>`・`--exclude=` のみ。make は
    ターゲット名・`-C dir`・`-jN`・`-k -n -s` のみ（`VAR=`・`-f`・`--eval`・`-E` は Deny）。find は
    `-exec* -ok* -fprint* -fls` を Deny。npm/pnpm は `test` / `run <name>` / `ci` / `install` のみで、
    オプションは `--` の後ろだけ。cargo は `--config*`、rg は `--pre*`、sort は `--compress-program` とその略記、
    gh は `alias`/`extension` を Deny。zip / go / rustc は表から外した（Deny）。
  - 書き込み先: cp mv ln install（最後のオペランドと `-t`）・curl/wget（`-o -O --output*`）・dd（`of=`）の
    宛先は既存の保護パス判定 `exclude::is_protected_path` にかけ、保護パスなら Deny。tee / truncate は
    従来どおり検出器側のルール（`tee-*` / `fileops-*`）で判定される。
  - 既知の限界（未検証）: cwd 内のシンボリックリンク経由で外へ出る相対パスは判定しない。cp 等の宛先判定は
    保護パスの述語に依存し、述語が知らないパスは Allow のまま。
  - **既知の穴（独立検証 2026-12-08 で実行確認済み、0.2.1537 時点で ALLOW。統合はユーザー判断で先行。
    再現テスト `tests/allowlist_holes2_red_20261208.rs` の ignore 付き 5 本、backlog で追跡）**:
    stdin をパスで渡すインタプリタ（`bash /dev/stdin`・`python3 /dev/fd/0`・`/proc/self/fd/0`）/
    `wget --use-askpass`・`git clone -c core.sshCommand=`・`gh ext`（別名）/ 保護パスへの書き込みのうち
    短いオプションのまとめ書き（`curl -so P`・`wget -qO P`）・ディレクトリ宛先（`cp x D/`・`cp -t D`・
    `curl --output-dir`・`wget -P`・`tar -C`・`unzip -d`）・ALLOW 表の書き込み語（`gzip P`・`xz P`・
    `tree -o P`・`xxd -r x P`）/ 標準外ディレクトリの絶対パス（`/tmp/evil/cat`）/ git の editor・template・
    ext-diff・merge strategy（`commit -e`・`--template=`・`pull --rebase=i`・`diff --ext-diff`・`merge -s`）。
    いずれも配布中だった 0.2.1524 でも ALLOW（回帰ではない）。
  - reason は `blastguard: complex shell syntax is denied` で始まり「simple command か && chain、または
    script ファイルに書き直す」advisory を含む（`KEEP_SRC_REASON_PREFIXES` / `Principle::Shape`、
    rule id は `complex-shape`）。Ask は返さない。
- **main の判定軸は「履歴から復帰できるか」**: Deny = main ref の破壊、宛先が main の force / delete /
  `+refspec` push、`git gc --prune` / `git reflog expire`（全 branch）、cwd / `-C` が main checkout のときの
  作業ツリー一括破棄（再帰・glob の rm、`git clean -f`、`git reset --hard`、`git checkout .`、
  `git worktree remove <main>`）。Allow = main への通常の merge / push、main checkout の単一ファイル
  の書き込み・編集・削除、linked worktree 内の作業ツリー操作。egress（`curl` 単体。`| sh` は上のコマンド語 allowlist で Deny）・`.git` gitdir
  ポインタ削除・`~/.claude/projects` への書き込みは Allow。保護パス（gate バイナリ・settings・
  `.git/hooks`・シェル初期化ファイル）への書き込みは Ask も含め Deny。
- **main の単一ファイル Write/Edit/redirect/tee は Allow**（`filetool-main-tree-refusal`・
  `tee-main-tree` は `.git/` 内のときだけ KEEP）。
- 旧挙動（広い Deny/Ask）を固定する既存テストは本裁定と矛盾する。別途 backlog で整理する。
