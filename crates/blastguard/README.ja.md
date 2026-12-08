# blastguard

> 🌐 [English](README.md) ・ **日本語**

**システムに害があるかもしれない操作だけを実行前に止める PreToolUse ガード**

## 目的

> **指針（最優先、2026-12-08 ユーザー裁定）: システムに害がある、かもしれない、なら Deny。それ以外は Allow。**
> プロジェクト内の rm や書き込みを止めることは目的ではない（むしろ Allow にしたい）。
> 害の対象の列挙と「かもしれない」の判定規則は [`docs/specs/blastguard-policy.md`](../../docs/specs/blastguard-policy.md)。
> 設計原則（2026-12-08 ユーザー裁定）:「なんでも受けいれるのではなく禁止事項をつくることで安定させ、できることは受けいれる」。
> 禁止事項（denylist。システム/保護/main のパス・ディスク破壊コマンド・sudo/doas/`su -c`・git の向き先を変える環境変数とオプション・
> 対象パスの位置の値が決まらない変数・クォートされていない glob・settings.json の `permissions.deny`）は指針 §2b に列挙。それ以外は受け入れる。
> 基準を満たせないから広く guard する、は品質が悪い。解決できる範囲を広げて「かもしれない」を減らす。
> 以下の記述のうち、この指針と食い違うもの（プロジェクト破壊の deny、Ask、main 作業ツリーの保護など）は
> 移行前の挙動の説明であり、指針に合わせて撤去していく対象である。

blastguard は Claude Code の **PreToolUse** フックである。エージェントが実行しようと
しているツール呼び出しを stdin から受け取り、純粋関数で **allow / ask / deny** の
三値を判定し、**allow 以外のときに** PreToolUse の JSON を出力して、その操作を実行前に
止める（`deny` は握り潰し、`ask` は人間に判断を渡す）。

判定対象は `Bash` / `Edit` / `Write` / `MultiEdit` / `NotebookEdit` の各ツール。
止めるのは「明らかに破壊的で、取り消しが難しい」操作に限られる。

- **Bash コマンド**: 再帰 `rm`（`rm -rf dir` など）、ワイルドカード `rm`（`rm *`,
  `rm path/*`）、`git clean -fdx` / `-fd`、`git reset --hard`（例外: rev が文字どおり `HEAD` で、`git status --ignore-submodules=none` が clean と
  確認でき、index に assume-unchanged / skip-worktree の entry が無い linked worktree checkout 内なら allow。probe 失敗は deny のまま）、作業ツリー破棄
  （`git checkout -- .`, `git checkout --force`）、上書きリダイレクト（単一の
  `>`）、ファイル切り詰め / 抹消（`truncate -s0`, `shred`）、ファイルシステム /
  デバイス書き込み（`mkfs.*`, `dd of=/dev/sda`）、再帰的なパーミッション / 所有者
  変更（`chmod -R 777 .`, `chown -R root .`）、`find` 経由の一括削除
  （`find . -delete`, `find . -exec rm …`）、fork bomb。
  さらに Bash 経由のシステムディレクトリへの書き込み（`> /etc/paths.d/zz`、`tee`、
  `cp` の着地先）、`/dev/tcp/` / `/dev/udp/`、破壊的なインタプリタプログラム
  （`python3 -c "import shutil; shutil.rmtree('/')"`）は deny、stdin からプログラムを
  読むインタプリタ（`… | python3 -`、`python3 /dev/stdin`）は判定を拒否する（下の
  「既知の high-frequency deny」節を参照）。
- **ファイル操作**: 既存ファイルを**空内容で置き換える** Write（＝ファイルの抹消）、
  および **git 内部**（`.git/**`）を上書きする Write は deny（保護パスの ask より先に判定するので、保護パスでもある `.git/config`・`.git/hooks/**` への Write も deny のまま）。**保護パス**（下記）への
  Write / Edit / MultiEdit / NotebookEdit は `ask`（人間が答えられない場では deny）。
  **システムディレクトリ**への Write / Edit / MultiEdit / NotebookEdit
  （`/etc/paths.d/x`、`/Library/LaunchDaemons/x.plist`、`/usr/local/bin/x` 等。Bash
  リダイレクトと同じ `SYSTEM_DIRS` と理由文）は deny（2026-11-01 ユーザー裁定、
  0.2.184）。書かれたパスと、カーネルが実際に書く実パスの両方で判定するので、
  dangling なファイル symlink・その連鎖・`/etc` へのディレクトリ symlink 経由も
  同じ deny。安全ルート内（`/opt` 配下に checkout したプロジェクト等）はリダイレクトと
  同じく除外。symlink を解決できない（ループ・読めないリンク）なら `ask`。`/var`
  （`$TMPDIR`、`/var/tmp`）は対象外。それ以外の Edit / MultiEdit / NotebookEdit は
  部分編集なので allow。

**この一覧は「形」であって「判定」ではない。** 上記のうち削除・切り詰め系
（`rm` / `find -delete` / `truncate` / `shred` / `>` / `git clean -f` /
`chmod -R` / `chown -R`）は、**対象がプロジェクト配下か `/tmp` 配下だと証明できた
場合にかぎり** `deny` ではなく `ask` になる（下の
[場所（blast radius）で判定する](#場所blast-radiusで判定する--0251) 節）。
証明できないもの・外に出るもの・保護パスは従来どおり `deny` である。

通常作業の邪魔をしないよう、明確に無害な形は通す — 非再帰の `rm file.txt`、追記
（`>>`）、fd リダイレクト（`2>&1`, `>&2`）、`/dev/null` 等への切り詰めリダイレクト
はいずれも allow である（例外: オペランドが `.git` そのものである非再帰 `rm` は
deny — linked worktree ではそれが `gitdir:` ファイルで、消すと checkout が repo から
切り離される。backlog eba15868）。

**ただし「曖昧なものは allow」ではない。** この段落はかつて「設計は意図的に保守的で
あり、曖昧なものはすべて allow に倒す」と書いていたが、それは `Ask` 導入前の二値時代の
記述であり、実挙動と正反対になっていた。解析できない構文を allow に倒す設計こそ
`model.rs` が名指しで廃した fail-open であり（CLAUDE.md 3 の模範例として引用されている）、
現在は `Decision::Ask` に解決する — コマンドについての判定ではなく、判定を推測することの
拒否である。散文が実挙動より安全側に見える話を語るのは CLAUDE.md 4 が禁じる罠なので、
ここに実挙動を書く。

なお解析器が出す `ask` は**人間が答えられる場合にのみ**出力される。headless / agent 主導の
セッションでは答える人がいないため `Decision::hardened` で `deny` へ強化される
（allow へは倒さない）。判定は `interactive::ask_available`（`CLAUDECODE=1` かつ
`CLAUDE_CODE_ENTRYPOINT=cli` のときだけ ask 可）で、`BLASTGUARD_ASK=never|always|auto`
（未設定は `auto`、未知の値は `never` 扱い）で上書きできる。

**注 — 同一セッションで同じ効果を 2 度目に deny しても `deny` のまま**
（2026-09-18 の operator 裁定「ユーザの指示を2度やぶるgateはいらない。2度目はaskせよ」は、
2026-12-04 の Ask 根絶裁定「permissionのAskは自律運用の邪魔なので根絶したい」で置き換え。
`src/main.rs` の `downgrade_on_repeat`、ルール `overlay-repeat-stays-deny`）。
2 度目と認識して理由にその旨を添えるが、出力は `deny` で `ask` は出ない。`Allow` は作らない。
台帳は `harness_core::repeat`（`~/.claude/harness-state/repeat/<CLAUDE_CODE_SESSION_ID>/`）で、
session id 未設定や台帳の IO 失敗では deny のまま。

**登録済み `/flow` driver セッションには `ask` を出さない**（2026-11-21 ユーザー裁定
「非破壊はAllow、他はDeny」、同日の補足「またaskされてたけど、これもallowに」）。payload の
`session_id` が backlog の driver registry（`~/.backlog/drivers/<project slug>/<fnv1a64(session)>.driver`、
heartbeat が 1800 秒以内。`src/flow_driver.rs` が読む。project は payload `cwd` の正規化した
main tree）に live 登録されているとき、Table B.5 層は session scratchpad
（`/private/tmp/claude-<uid>/<slug>/<session id>/scratchpad/`）内、または自 worktree の
`target/` 配下の通常ファイルをトップレベルで実行するものに意見を出さず（同じ行に
そのファイルへ書き得るものが無く、system bin だけの `PATH` 以外の注入変数が無いこと）、
それでも残る `Ask` は元の理由付きで `deny` として出す（block log の kind は
`ask-hardened-to-deny`、payload をそのまま記録）。上の 2 度目 deny の ask 化はそこでは
行わないので `deny` は `deny` のまま。登録が無い・stale・別セッションのもの・registry が
読めない場合は判定を変えない。パースできない payload は session id が読めないので対象外。

介入が実際に何を防いだかは `blastguard retro` で事後検証できる（本 README 末尾の
「事後検証」節を参照）。

さらに、リポジトリの**設定ファイル**に対する編集 / 削除は、形が破壊的に見えても
`.claude/**`、`**/package.json`、`**/*.toml` / `*.yaml` / `*.yml` / `*.lock`、
`.config/**` などは除外（allow）する。**ただし `.claude/settings.json` /
`.claude/settings.local.json` / `.claude/hooks.json` / `.claude/hooks/**` /
`.githooks/**` / `.git/hooks/**` / `.git/config`（`core.hooksPath` を決める。backlog 03885f11）、デプロイ済みプラグインの実行ファイルと hook 配線（`.claude/plugins/cache/**/bin/**`・
`.claude/plugins/cache/**/hooks/**`。exec bit を外された launcher は `Permission denied` で起動せず、
finding も出ないので gate が赤ではなく暗転する — backlog 1b82a049。ここでは読み/実行権の剥奪・`rm`・`mv` は deny、
書き込みは ask〈人間が答えられない場では deny に硬化〉、読み取りと `chmod +x` は allow）
、シェルの rc ファイル（`.zshrc`・`.bashrc`・`.profile` 等）、ゲート設定 toml
（`deny.toml`・`blastguard.toml` 等。全リストは `src/exclude.rs` の `PROTECTED_GLOBS`）
など、どのゲート・フックが動くか自体を決めるファイルはこの除外の
**対象外**である（守護者自身を無効化する経路を塞ぐため、この一群は設定ファイル除外より
優先される）。書き込み（Write / Edit / `>` / `cp` / `sed -i` 等）は `ask`（人間が
答えられない場では deny）、書かずに無効化する操作（`rm`・`mv`・`chmod -x`）は deny。
また `.claude/plugins/**`・`.claude/projects/**` は設定ではなく状態なので除外しない。唯一の例外は、worktree 置き場
（`$HOME/.condukt/worktrees/<wt>/…`、`<parent>/.harness-worktrees/<wt>/…`）にある
linked worktree チェックアウトの**内側**のファイルで、絶対パスで指定された
Write/Edit または単一の素のコマンドに限り、保護パス規則を適用しない（そのチェックアウト
自身の作業物であるため。2026-10-03 のユーザー裁定）。

**さらに `.claude/worktrees/` 配下のチェックアウトは、設定ファイルではなくソース**
として扱う（0.2.63）。CLAUDE.md 8 は実装作業を worktree でのみ行うことを義務づけており、
その置き場が `.claude/worktrees/` である。パスに `.claude` が含まれるという一点だけで
除外していた結果、**作業が行われる唯一の場所でルールが一切効いていなかった**。実測
（2026-09-10、0.2.62 のデプロイ済みバイナリ。git 追跡・ファイルの存在・payload の cwd を
固定し、ディレクトリ名 1 個だけを `.claude` と `notclaude` で振った）:

```text
形                                         .claude/worktrees 内   外
target/CACHEDIR.TAG への truncate redirect   ALLOW                ask
src/main.rs への truncate redirect           ALLOW                ask
target の再帰削除                            ALLOW                ask
src の再帰削除                               ALLOW                ask
チェックアウト自体の再帰削除                 ALLOW                ask
```

現在はチェックアウト境界より後ろの**相対パス**を除外リストに掛ける。つまり
チェックアウト直下の `Cargo.toml` は `Cargo.toml` として除外されたまま、
チェックアウト内の `.claude/agents/x.md` も `.claude/agents/x.md` として除外された
まま、チェックアウト内の `src/main.rs` は除外されなくなる — worktree の外と
まったく同じ扱いになる。除外を消すのではなく根を付け替えるのは、消すと worktree の
中だけ `Cargo.toml` の編集が騒がしくなり、除外が抑えていたノイズを作業場所に
呼び戻してしまうからである。

## 場所（blast radius）で判定する — 0.2.51

**0.2.50 までのルールは「形」だけを見ており、「どこ」を見ていなかった。** 実測
（0.2.50 のフック本体に実際の PreToolUse ペイロードを流した結果）:

```text
rm -rf target   -> deny: recursive rm (-r) can delete an entire directory tree
rm -rf /tmp/foo -> deny: recursive rm (-r) can delete an entire directory tree
rm -rf /usr/lib -> deny: recursive rm (-r) can delete an entire directory tree
rm -rf /        -> deny: recursive rm (-r) can delete an entire directory tree
```

被害範囲が桁違いの4つが同じ判定・同じ理由文になる。これは厳しいゲートではなく
**情報を持たないゲート**であり、`rm -rf target` を通せない操作者は削除をやめるのでは
なく、**より解析の薄い経路**（python の `shutil.rmtree`、生成したシェルスクリプト、
`--dangerously-skip-permissions`）へ回る。つまり誤検知は無料ではなく、ゲート自身の
視界から作業を追い出していた。

そこで **安全ルート（safe root）の allowlist** を導入した（危険パスの denylist では
ない — 未列挙が allow へ倒れる denylist は CLAUDE.md 3 に反する）。判定は
`src/scope.rs` の三値（`Inside` / `IsRoot` / `Outside` ＋ `Undetermined`）で、
**`Inside` だけが判定を緩められる**。

- **安全ルート**: セッションの `cwd`（＝作業中の worktree）、`CLAUDE_PROJECT_DIR`、
  `/tmp`・`/var/tmp`（＋環境変数 `TMPDIR`）。`/`・`/usr`・`/mnt/c/Users`・`$HOME`
  などは安全ルートになれない（`NEVER_A_ROOT` と 2 コンポーネント下限）。
- **緩和される判定**: 対象が**すべて**安全ルートの*厳密な*配下に解決できたときだけ、
  `deny` → **`ask`** に変わる（`allow` にはならない。例外は下の
  「worktree 置き場」と「再帰 `rm` は消えるものの中身で判定する」— どちらも再帰
  `rm` だけが `allow` になりうる）。対象コマンドは 再帰/ワイルド
  カード `rm`、`find -delete` / `-exec rm`、`truncate` / `shred`、切り詰め `>`
  リダイレクト、`git clean -f`、`chmod -R` / `chown -R`。
- **緩和されないもの**（すべて実測でテストに固定済み — `tests/scoped_destructive.rs`）:
  安全ルートの外（`/usr/lib`, `/`, `/mnt/c/Users`, `$HOME`）／リテラルなパスでない
  もの（`$VAR`, `~`, `` `pwd` ``, `*`, `{}`）／解決できない `cd`（`cd $VAR && rm -rf
  target`）／`cd` で外に出る相対パス（`cd /usr && rm -rf lib`）／**安全ルートそれ自身**
  （`rm -rf .` は `.git` ごと消えるので deny のまま）／**保護パス**（`.git`,
  `.claude/settings.json`, `.githooks/**` は場所で免罪されない。linked worktree
  チェックアウト内側の例外は上記のとおり）／**symlink で外へ
  出るもの**（実パスを解決してから判定する。ただし `..` は symlink 解決の*前に*字面で
  畳むので、`<project>/lnk/../x` のように外向き symlink の後ろに `..` を置いた綴りは
  ここでは止まらない — 下の「既知の未修正事項」）／`find . -delete` のように絞り込み述語を
  持たない全走査。
- **`ask` は人間がいる場合のみ**。headless / condukt worker / cron では
  `Decision::hardened` が `deny` へ戻す。**ただし 0.2.53 でこの一文は条件付きになった** —
  承認の記憶（下記）は `hardened` より**手前**で走るので、対話セッションで人間が
  この効果そのものを承認していれば headless 実行でも `allow` になりうる。それが
  この機能の目的（答えられない ask で溺れているのは自律セッションの側）であり、
  その承認は「このパラメータ・この実パス・この内容」に対する人間の判断の記録であって、
  そのどれかが動いた瞬間に失効する。**記憶が空のとき（初回）の脅威モデルは 0.2.50 と同一**。
- ライブラリ利用（`detect::detect`）は**位置モデルなし**のまま。実パス解決は
  フック本体が注入する resolver（`scope::RealPathResolver`）だけが行うので、
  `detect` は従来どおり純粋関数であり、condukt / specguard / daily の
  `sh -c` 経路の判定は一切変わらない。

### worktree 置き場の中の再帰 `rm` は `allow` — 0.2.82（ユーザー裁定）

2026-09-30 のユーザー裁定（backlog 873651b9、「worktreeへの削除を制限しているhookを
排除して」）により、**worktree 置き場（worktree storage root）の厳密な内側だけを
対象とする再帰 `rm`（`-r`/`-R`/`--recursive`）は確認なしで `allow`** になる
（headless / condukt worker でも `allow`）。契機は subagent が
`rm -rf ~/.condukt/worktrees/pgv-target` を `recursive rm (-r) can delete an entire
directory tree` で拒否されたこと。

- **worktree 置き場**: `$HOME/.condukt/worktrees`（`HOME` が絶対パスのときのみ）と、
  payload の `cwd`・`CLAUDE_PROJECT_DIR` それぞれについて — パスに `.harness-worktrees`
  というコンポーネントがあればそこまで（最後のもの）、無ければ
  `dirname(P)/.harness-worktrees`。安全ルートとは**別の集合**で、再帰 `rm` 以外の
  動詞（`truncate`、`find -delete`、`git clean` …）には何も与えない。`NEVER_A_ROOT`／
  `$HOME` 不可／2 コンポーネント下限は派生ルートと同じ。
- **置き場として数えるのは「今、実在する本物のディレクトリ」だけ**（0.2.84、独立
  検証者が 0.2.83 で `ln -s ~/Documents <親>/.harness-worktrees` → `rm -rf
  <親>/.harness-worktrees/precious` が `allow` になる脱出を実測したための修正）:
  - アンカー（`.condukt/worktrees` は `$HOME`、`.harness-worktrees` はその親）は
    resolver で実パス化してよい（`/tmp` → `/private/tmp` のような**アンカーより上**の
    symlink は許容）。
  - **アンカーより下**の各コンポーネント（`.condukt` と `worktrees`、または
    `.harness-worktrees`）を `lstat` し、**symlink でないディレクトリ**でなければ
    置き場にしない。symlink の `.condukt`・symlink の `worktrees`・symlink の
    `.harness-worktrees`・通常ファイル・**存在しない**置き場はすべて置き場ではない
    （存在しない置き場を親経由で解決して置き場扱いすることはもうない）。
  - 検査中の IO エラーは「置き場ではない」（＝従来の deny/ask 経路。allow にはならない）。
    この `lstat` は resolver が渡されたとき（フック本体）だけ行う。
- **1 コマンド内での差し替えを塞ぐ規則**: 置き場の検査は*判定時*のものなので、
  同じコマンドの前段（`ln -s X <置き場> && rm -rf <置き場>/p`、
  `mv <置き場> 退避先 && ln -s X <置き場> && rm -rf <置き場>/x`、`mkdir`、`cp`、
  リダイレクト、`bash -c` …）が `rm` の実行前に置き場をすり替えうる。そこで
  **トップレベルのコマンド全体が「素の `rm` / `cd` だけ」でできているときに限り**
  この `allow` を出す: 全文字が英数字（Unicode 可）・空白・`/ . _ - + , = : @ %`
  または区切り `;` `&` `|` のいずれかで、`;` `&` `|` で分けた各セグメントが空か、
  先頭の語がちょうど `rm` か `cd`。引用符・`$`・バッククォート・括弧・波括弧・
  `<` `>`・glob・`~`・`#`・`!`・バックスラッシュ・改行/タブは 1 つでもあれば対象外
  （`rm -rf x 2>/dev/null`、`/bin/rm`、`FOO=1 rm`、`sudo rm` も対象外）。対象外の
  コマンドは従来どおりの判定（deny / ask）になる。
- **`cd` 規則**（0.2.86、独立検証者が 0.2.85 で脱出を実測したための修正）: 判定側の
  cwd 追跡は「`cd` は必ず成功し、次のセグメントに効く」と仮定して、後続 `rm` の相対
  オペランドを `cd` 先に対して判定する。実行時はそうならない — `cd <置き場>/s & rm -rf src`
  （`cd` はバックグラウンドのサブシェル）、`cd <置き場>/存在しない; rm -rf src`、
  `cd <置き場>/存在しない || rm -rf src`（`cd` 失敗後に元の cwd で `rm`）、
  `cd X | rm -rf src`（別サブシェル）は、どれも判定されていない `<元の cwd>/src` を
  消す。そこで**コマンド中に `cd` が 1 つでもあれば、`rm` の全オペランドが絶対パス
  （`/` 始まり）のときだけ** worktree の `allow` を出す（先頭のオプション語の後は
  `/` 始まりの語しか許さない。`--` 以降・単独の `-`・オペランド後の `-x` も相対扱い）。
  `cd` の無いコマンドの相対オペランドは payload の cwd（＝実行時の cwd）で判定される
  ので従来どおり対象になる。この規則自体は `&&` とそれ以外を区別しない、粗いが閉じた規則。
  **唯一の例外**（`cd D && CMD` を `CMD` の絶対パス表記と同じ判定にするための修正）:
  コマンドが**ちょうど** `cd D && 残り` の形で、`D` が字面どおりの絶対パス（展開・引用符・
  glob・`~`・`.`/`..` 成分・`cd` のオプションなし）かつ実在する本物のディレクトリに解決され、
  残りに `;`・`|`・改行・`..`・`&&` 以外の `&` が一切無いときに限り、適格性を「残り」単体でも
  判定する（`src/detect/rm.rs` の `literal_cd_and_rest`）。`&&` だけで繋がれていれば `cd` 失敗時に
  残りは走らず、別サブシェルにもならないので、残りの相対オペランド（判定時には既に
  `D/<オペランド>` に書き換え済み）は絶対パス表記と同じ判定になる。それ以外の形は従来どおり。
- **`..` 規則**（0.2.88、独立検証者が 0.2.87 で脱出を実測したための修正）: 位置判定
  （`scope`）は `..` を**字面で**畳んでから symlink を解決するが、カーネルは `..` を
  symlink を辿った**実際の親**に対して解決する。そのため worktree 内に外を指す
  symlink `lnk` があると、`rm -rf <置き場>/w/lnk/../v2` は `<置き場>/w/v2` と判定されて
  `allow` になり、実際には `<外>/v2` を消していた（相対の `lnk/../x`、入れ子の
  `sub/lnk2/../x`、`x` が外向き symlink のときの末尾 `<置き場>/w/x/..` も同様）。
  そこで **`rm` セグメントの `rm` 以降のどの語にも `..` というパス成分（`..`、`../x`、
  `a/../b`、`a/..`、`--opt=../x`）が無いときだけ** worktree の `allow` を出す。
  置き場の内側に留まる `..` も含めて一律に対象外（従来の判定へ落ちる）。判定は
  cwd 追跡で書き換えられる前の生のコマンド文字列で行う。
- **payload の cwd の規則**（0.2.90、独立検証者が 0.2.89 で脱出を実測したための修正）:
  同じ食い違いは判定の*基点*でも起きる。payload の cwd が `<置き場>/w/lnk/..`（`lnk` は
  外向き symlink）だと、位置判定は字面で畳んだ `<置き場>/w` を基点に `rm -rf sub` を
  内側と判定し `allow` にしていたが、プロセスは `<lnk の指す先の親>` にいる。0.2.89 にも
  「基点に `..` があれば対象外」という検査はあったが、畳まれた*後*の値を見ていたので
  決して発火しない死んだコードだった。今は `SafeRoots::new` が**正規化前の生の値**で
  判定する: payload の cwd（および絶対パスのときの `CLAUDE_PROJECT_DIR`）に `..` か `.`
  というパス成分がある、または cwd が絶対パスでない場合、**置き場を 1 つも作らない**
  （`$HOME/.condukt/worktrees` も含む）ので、そのセッションでは worktree の `allow` は
  一切出ない（従来の判定へ落ちる）。**検証していないこと**: Claude Code が cwd を
  論理パス（bash の `cd` が作った文字列）と物理パス（`getcwd()`）のどちらで保持するか。
  推論としては（テストした保証ではない）、bash の既定の論理 `cd ..` は `$PWD` の最後の
  成分を字面で落としてからその*字面上の親*へ `chdir` するので、既定では物理的な cwd は
  論理文字列が指すディレクトリと一致し、`$PWD` に `..` は残らない。`cd -P` は物理パスを
  返す。いずれにせよ、この規則は届いた文字列そのものに適用される。
- **どの検査が何を止めているか**（誇張しないための注記）: *判定時点で既に* symlink で
  ある置き場は、`lstat` 検査と「置き場は resolver 上で自分自身の実パスであること」の
  検査の**両方**で弾かれ、後者だけで全ケースが弾ける（symlink 経由のオペランドも
  実パス化で外側になる）。したがって `lstat` は多重防御であり、テストはこれを単独では
  検証していない（symlink を辿るよう改変してもテストは通る）。*同じコマンド内*の
  すり替えを止めているのは「素の `rm` / `cd` だけ」規則、`cd` 後の相対オペランドを
  止めているのは `cd` 規則、`..` と symlink の食い違いを止めているのは `..` 規則
  （基点側は payload の cwd の規則）で
  ある（位置判定そのものは `..` を字面で畳むので、これを止めていない）。「素の
  `rm` / `cd` なら安全」という一般的な保証はしていない。
- **塞いでいないもの**: *別の*ツール呼び出し（先行するバックグラウンドジョブ、並行
  セッション）が判定と `rm` の間に置き場やその中身を作る・動かす・リンクする競合
  （呼び出しをまたぐ TOCTOU）。また、先行するコマンドで実在する本物の置き場へ `mv`
  して入れたもの（`mv ~/Documents <置き場>/x` の後の `rm -rf <置き場>/x`）は、置き場の
  中の本物のディレクトリとして `allow` で削除できる（symlink を置いた場合は実パス化で
  外側になり `allow` にならない）。
- **全オペランド**が `..` 成分を含まないリテラルパスで、実パス（symlink 解決後）が
  置き場の*厳密な*内側にあるときだけ `allow`。
- **変わらないもの**: 保護パスの優先（`<置き場>/x/.git/hooks` などは従来どおり deny）
  ／置き場それ自身とその上（`rm -rf ~/.condukt/worktrees` は deny）／内外混在
  （従来の判定へ落ちる）／glob（`~/.condukt/worktrees/*`。linked worktree チェックアウトの
  厳密な内側を親とする wildcard は 0.2.287 から別規則で `allow`、下記）／`..` 成分を含む
  オペランドすべて（外へ出るかどうかに関わらず）・symlink で外を指すもの／解決できないパス（`Undetermined` は allow にならない）／
  ライブラリ利用（`SafeRoots::none()` には置き場が無い）／非再帰 `rm`・`rm -d`。
- **既知の未修正事項**: 安全ルート（プロジェクト・一時ディレクトリ）に対する `ask`
  経路は `..` を字面で畳んだまま判定する。`rm -rf <project>/lnk/../x`（`lnk` が外向き
  symlink）はプロジェクト内として `ask`（headless では deny）になり、質問文は
  プロジェクトを名指しするが、実際に消えるのは `<lnk の指す先の親>/x`。`cd lnk/..` による
  cwd 追跡も、`<project>/lnk/..` と綴られた payload の cwd も同様にずれる（payload の
  cwd の規則が止めるのは worktree の `allow` だけで、この `ask` は止めない）。`allow` にはならないが、人間に見せる質問が誤っている。

### linked worktree チェックアウト内の作業ツリー破棄・wildcard `rm` は `allow` — 0.2.287（ユーザー裁定 2026-11-07）

削除方針の裁定（「消してはいけないのはシステム構成と取り返しのつかない資産だけ。管理された
使い捨ての場所にある作業成果物は消してよい」）により、**管理された使い捨ての場所**（worktree
置き場の直下にある linked worktree チェックアウト、および `/tmp`・`/private/tmp`）の中の次の操作は
確認なしで `allow` になる。

- **git の作業ツリー破棄**（`git restore`、`git checkout --force` / `-- .` / `.` / `-- <path>`、
  `git reset --hard`、`git clean -f[dx]`、`git switch --force` / `--discard-changes`、
  `git stash -u` / `-a`）: git が repo を探す起点のディレクトリ（`-C <dir>`、無ければ
  そのセグメントの解決済み cwd — 行頭の `cd D && ` を含む）が**それ自体** linked worktree
  チェックアウトであるとき。チェックアウトかどうかはパス文字列ではなく**ディスクの観測**で決める
  （`SafeRoots::is_linked_worktree_checkout`）: worktree 置き場の直下 1 階層の実ディレクトリ
  （symlink でない）で、`.git` が `gitdir:` で始まる通常ファイル、置き場より下に symlink が無い。
  `--work-tree` は同じチェックアウトを指すときだけ可。
  - **ユーザー裁定 2026-11-20（backlog 606a93ab）による限定**: 無条件の `allow` は
    **自セッションの worktree**（セッション cwd を含むチェックアウト）だけ。それ以外の linked
    チェックアウト（他セッションのもの。セッション cwd が無い場合も「他」扱い）では、
    `git status --porcelain --untracked-files=all --ignore-submodules=none`（`clean -x`/`-X` では
    `--ignored` も）が空で、`git ls-files -v` の全エントリが `H` のときだけ `allow`。未コミットの
    変更がある、または probe が失敗・タイムアウトした場合は `ask`（subagent では `deny`）。
    判定はチェックアウト全体の clean さであり、pathspec 単位ではない。
  - 行全体の条件（`git_worktree_eligible`）: 1 つの素の `git` コマンド（または
    `literal_cd_and_rest` が受理する `cd D && git …`）。区切り文字・クォート・`$`・glob・
    リダイレクト等なし、先頭語がちょうど `git`、どの語にも `..` 成分なし。`-C`（1 回まで）と
    `--work-tree` 以外のグローバルオプション（`--git-dir`、`-c`、`--config-env` …）があれば対象外。
  - **据え置き（従来の判定のまま）**: primary の作業ツリー（`.git` ディレクトリ）、チェックアウトの
    サブディレクトリ、置き場そのもの、symlink 経由の綴り、展開できない `-C "$WT"`、`..` を含む綴り、
    複合コマンド、チェックアウトの probe 失敗。`git stash clear` は**対象外**で常に deny
    （`refs/stash` は全 worktree で共有され、linked worktree から primary の stash が見えることを
    実測した — clear は他セッションの stash も全部消す）。`git stash drop [<stash>]` は
    2026-11-08 のユーザー裁定（「drop のみ Allow」）で**どこでも allow**。オブジェクトストア破壊（`gc --prune` 等）と
    保護パスの判定も変わらない。
  - 併せて `git clean` の閉じ込め判定は `-C` / `--work-tree` が示すディレクトリを基準にする
    （以前はセッションの cwd で判定していた）。綴りが解決できない場合は従来の基準のまま。
- **wildcard を含む再帰 `rm`**（`rm -rf <wt>/subdir/*`）: wildcard の親ディレクトリがチェックアウトの
  **厳密な内側**（`classify_worktree_checkout` が `Inside`）なら、`/tmp` wildcard と同じ行条件
  （`tmp_glob_rm_eligible`）で `allow`。親そのものが保護パス（`<wt>/.githooks/pre-*`）なら据え置き。
  展開先が保護名に当たりうる場合（裸の `*` は常に当たりうる）は `Ctx::in_worktree_checkout` の
  リフト（絶対パス・1 つの素のコマンド）が要る。チェックアウトそのもの（`<wt>/*`）は対象外。

## 再帰 `rm` は「何が消えるか」で判定する — 0.2.95（ユーザー裁定、backlog 3aa215e1）

### 削除の原則

2026-09-30 のユーザー裁定（原文）:

> 削除していいがhookのせいで削除できないというのは基本的にまちがっている。削除できるか、
> できないかの問題。削除してはいけないのはシステムの構成、資産の破壊を意味するもの。
> 作業や復帰できるものは削除していい

プロジェクト内のパスについては「復帰できるなら許可」。したがって再帰 `rm`
（`-r`/`-R`/`--recursive`、**リテラルなオペランドのみ**）は「形」（`-r` だから木ごと
消せる）ではなく、**オペランドに何があるか**で判定する。実装と判定表は
`src/deletion.rs` のモジュール doc、ルート集合は `src/scope.rs`、git の観測は
`src/reversible.rs` の `probe_tree`。

### 判定表

**`allow`（確認なし。headless でも）** — **全オペランド**が次のいずれかの*厳密な*内側
（ルートそれ自身は含まない）にあるとき:

1. **worktree 置き場** — 上の節のとおり（変更なし）。
2. **一時ディレクトリ** — `/tmp`、`/private/tmp`、`$TMPDIR`（`/var/folders/.../T` など。
   `/var/tmp` は含まない）。`$TMPDIR` は HOME が分かっているときだけ、かつシステム
   ディレクトリ（`TMPDIR=/etc` → `/private/etc` など。`/var/folders` の下は除く）でも、
   `$HOME` やその祖先でも、`$HOME` の下（`TMPDIR=$HOME/src`）でもないときだけルートになる
   （0.2.95）。
3. **キャッシュ** — `$HOME/.cache`、`$HOME/Library/Caches`。
4. **ビルド成果物** — git 作業ツリー内で、オペランドが既知のビルド出力名
   （`target` `node_modules` `dist` `build` `out` `.next` `__pycache__`
   `.pytest_cache` `.mypy_cache` `.ruff_cache` `.gradle` `coverage` `.turbo`）の
   ディレクトリそのものかその中にあり、**かつ** `git check-ignore` がそのディレクトリを
   ignored と答え、オペランド以下に追跡ファイルが無く、`git status` の項目が `!!` だけ。
   ignored だけでは足りない（`.env` は ignored で、しかも替えが利かない）— 名前と
   ignored の**両方**を要求する。
5. **git から完全に復元できるもの** — git 作業ツリー内（作業ツリーのルートそれ自身は
   除く）で、`git status --ignored=matching --untracked-files=all` がオペランド以下に
   **何も**報告しない（未追跡・変更/ステージ/削除・ignored のいずれも無い）、かつ
   submodule（gitlink）も、assume-unchanged / skip-worktree など `H` 以外の状態の
   index エントリも無いとき。

**`deny`（失われる内容を名指しする）** — git 作業ツリー内のオペランドについて、git が
**実際に**未追跡・未コミットの変更・ignored（ビルド出力でない）内容を報告したとき
（例: ``recursive rm would destroy content git cannot restore — `dirty`: 1 with
uncommitted changes (e.g. `dirty/m`)``）。1 つでもあれば、他のオペランドが `allow`
相当でもコマンド全体が `deny`。これは従来この経路が出していた confined `ask` を置き換える。

**`deny`（削除してはいけないもの。0.2.94 から）** — オペランドが次の*それ自身*であるとき:
各クラスのルートそれ自身（`rm -rf /tmp`、`rm -rf ~/.cache`、worktree 置き場のルート、
作業ツリーのルート。ただし `/tmp`・`$TMPDIR`・キャッシュ・worktree 置き場の*厳密な内側*に
ある clone のルートは、先のクラスで `allow`）、`$HOME` そのもの・`$HOME/<x>` 直下（ホーム直下の設定）・`$HOME` の
祖先、システムディレクトリ（`/`、`/etc`、`/usr`、`/System`、`/Library`、`/bin`、
`$TMPDIR` 外の `/var` …。ただし `/var/tmp`・`/private/var/tmp` の*厳密な内側*は
システムディレクトリ扱いしない — 仕様の「`$TMPDIR` 外の `/var`」からの意図的な逸脱。
そこは git のクラスとホーム・ルートの拒否で他のパスと同じに判定するが、`/var/tmp` は
一時ディレクトリのルートではないので、そこにあるだけでは `allow` にならない）。
1 つでもあれば全体が `deny`（他のオペランドが `allow` 相当でも）。

0.2.93 ではこれらが従来の判定に落ちていたため、cwd や `/var/tmp` などのセッションの
安全ルートの内側にあると confined `ask` に弱まっていた（安全ルート内の偽の HOME や git
リポジトリで、ホーム・キャッシュのルート・復元できない内容の `deny` が `ask` になった）。
0.2.94 からはこれらは**判定済みの `deny`** で、安全ルートの内側でも `ask` にならない。
confined `ask` が残るのは「判定不能だが安全ルート内」の場合だけ。

**git が ignored と答えないビルド出力名のディレクトリ**（例: 追跡された `target/`）は
4. には当たらず（名前だけでは何も与えない）、5. で他のパスと同じに判定する:
完全に clean なら `allow`、未追跡・変更・ignored の内容があれば `deny`
（2026-10-01 の裁定: 「復帰できるなら許可」が仕様の脱出例の一行に優先する。その一行が
指していたのは変更を含む追跡された `target`）。git がそもそも答えなかった候補は判定不能。

### 判定不能は拒否側

次のどれでも `allow` は出ず、従来の判定（`deny`、または headless では `deny` に戻る
confined `ask`）のままになる（CLAUDE.md §3）:
git の probe の失敗・タイムアウト（各呼び出し 1.5 秒）・解析不能な出力／存在しない・
実パス化できないパス／今この瞬間に本物のディレクトリでないルート（symlink の
`~/.cache`、存在しない `$TMPDIR` など）／**ルートとオペランドの間（オペランド自身を
含む）のどこかにある symlink**（`/tmp/x -> $HOME` の `rm -rf /tmp/x/`、プロジェクト内の
`target -> ..`。ルートより上の `/tmp` → `/private/tmp` は許容）／`..` や `.` という
パス成分を含むオペランド（`rm -rf /tmp/../Users/me/src`、`rm -rf target/../src`、
`rm -rf ./target`）／正規化されていない payload の cwd／`cd` があるときの相対
オペランド（上の `cd` 規則の例外 `cd <実在する字面の絶対パス> && …` を除く）／`rm`・`cd` 以外のセグメント（`mv $HOME/src /tmp/x && rm -rf /tmp/x`、
`rm -rf x 2>/dev/null`）／シェル展開・引用符・glob 文字／単独の `-`、`--`、最初の
オペランドより後ろのオプション風の語。

優先順位は変わらない: 保護パス（`.git`、`.git/hooks`、`.git/config`、`.claude`、`.githooks`、ゲート
設定。linked worktree チェックアウト内側は除く）の `deny` が最初、次に worktree 置き場の `allow`、次に設定ファイル除外、その後に
この節の判定。ライブラリ利用（`detect::detect`、`SafeRoots::none()`）には一時・
キャッシュのルートも git probe も無いので、従来の判定のまま。

### 塞いでいないもの

- 呼び出しをまたぐ TOCTOU（*別の*ツール呼び出し・並行セッションが判定と `rm` の間に
  木を変える）。
- *先行する*コマンドが作った状態（前の呼び出しで `mv ~/Documents /tmp/x` した後の
  `rm -rf /tmp/x` は `allow`。symlink を置いた場合は上の規則で `allow` にならない）。
  同様に、前の呼び出しでコミットされた内容は「git から復元できる」と判定される。
- git 自身の見え方に依存する部分（LFS のような内容を変える clean filter の実体など、
  この probe がモデル化していない方法で `git status` から隠れる内容）。
- 存在しないパスは 4./5. の `allow` にならない（probe が観測できない）— 何も消えない
  にもかかわらず従来の判定になる。

## 一度承認した効果は二度聞かない（承認の記憶）— 0.2.53

`ask` は正しいが**繰り返す**。5 分前に人間が承認したコマンドを、次の実行でも、その次でも
聞き直す。これは体裁の問題ではない: 2026-08-24 に姉妹クレート `taintguard` が
**ユーザー裁定で撤去された**のがまさにこの失敗形で、日常作業について聞くゲートは
操作者に「質問を読まない」ことを教える。0.2.53 は**質問を消さずに繰り返しだけを消す**。

### 記憶するのは「スクリプト」ではなく「効果」

承認の鍵（fingerprint）は次の 3 つを含む。どれが変わっても**別の鍵**になる。

| 鍵の成分 | 変わると何が起きるか | なぜ必要か |
|---|---|---|
| 空白正規化したコマンド本文 | `chmod -R 755 sub` の承認は `chmod -R 777 sub` に**効かない** | 効果はパラメータに宿る |
| 各トークンの**解決済み実パス** | 承認後に symlink を張り替えると鍵が**移動する**（継承しない） | `exclude.rs` は意図的に canonicalize しないので、記憶と組み合わせると「一度承認してから張り替える」が成立してしまう |
| 各対象の**内容ハッシュ** | 承認済みの対象が書き換わったら**再判定**される | 「過去に実行されても変更があったときは再度判断すべきである」 |

さらに**着地点で囲われている**: fingerprint が計算できるのは、全トークンが安全な root の
**厳密な内側**（`scope::Placement::Inside`。`scope` が「唯一 verdict を緩めてよい」と
明記している variant）に解決したときだけ。**project 外に及ぶ効果は「条件付きで承認済み」
ではなく、そもそもこのストアに表現できない。**

### 方向は `Ask` → `Allow` の一方向だけ

降格は `Decision::Ask` の**唯一の arm** の中にあり、`Deny` は構造的に届かない
（「今は降格していない」ではなく「この関数の変更 arm から到達できない」）。blast radius を
上げることも、承認を自分で作り出すこともない。

### 記録は PostToolUse で行う — 人間の「はい」を観測できる唯一の場所

PreToolUse フックは**人間が何と答えたかを知れない**。だから 2 段構えにする:

1. **PreToolUse**: 承認が無ければ `ask` を返し、そのとき人間が見ている世界の状態を
   fingerprint にして `pending/` に置く。
2. **PostToolUse** (`blastguard record-approval`): pending を `approved/` へ昇格する。
   **ツールが実際に走ったこと自体が「はい」の証拠**である — `deny` は PostToolUse に
   到達せず、拒否された `ask` は走らないので、`approved/` に入るのは実行されたものだけ。

pending は**決して承認ではない**。もし pending を承認扱いにしたら、blastguard は
「聞いただけ」の全コマンド（人間が拒否したものを含む）を承認することになる。
昇格は pending を**消費する** — 1 回の ask に対して 1 回の承認。

fingerprint そのものを PostToolUse で計算し直せない理由も同じところにある: その時点では
コマンドが既に対象を変えてしまっている（`rm -rf x` の後で `x` は存在しない）ので、
再計算した鍵は**将来の PreToolUse が二度と観測しない状態**を指す。だから鍵の探索は
コマンド同一性（`command_key`）だけで行い、昇格するのは PreToolUse が計算した
fingerprint — **人間が実際に見た状態** — である。

### 判定不能はすべて「承認なし」＝ ask のまま（CLAUDE.md §3）

`Lookup` は三値（`Approved` / `NotRecorded` / `Undetermined`）で、bool ではない。
以下はすべて `Approved` にならない:

- **展開・置換・引用**（`$VAR` / `` `cmd` `` / `'` / `"` / `\`）— 実行時にしか値が
  存在しないので、同じ**本文**は同じ**効果**ではない。引用は空白トークナイザが
  忠実に分割できないので、**不完全なトークナイズは ask へ縮退する**（`detect` の
  パーサを二重に持たない）。
- 安全な root の内側に解決しないトークン（`Outside` も `IsRoot` も不可）。
- 存在するが内容を読めない・64 MiB を超える対象。
- ストアの IO 失敗、パースできないエントリ、**自分が置かれている fingerprint 名を
  名乗らないエントリ**（切り詰め・手編集がファイル名だけで承認を得るのを防ぐ）。
- 空のストア → `NotRecorded` = 初回 = ask。

**読めなかったものを根拠に `Approved` を返す経路は 1 本も無い。**

### アンチ空虚の対照実験（`tests/approval_memory.rs`）

「聞かなくなった」だけを測ると、**何も聞いていなくても通る**。だから両方向を測る。
実装前に RED を観測してから GREEN にした（4 件が「記憶が効く」側の assertion で
ちょうど落ちた）:

| # | 対照 | 期待 |
|---|---|---|
| 0 | 記憶なしの baseline | **ask する**（これが無いと以下の「聞かない」が空虚になる） |
| i | 同一コマンド・同一パラメータ・対象不変の 2 回目 | 聞かない |
| ii | パラメータを変える（`755`→`777`、オペランド追加） | **また聞く** |
| iii | 対象の内容を書き換える | **また聞く** |
| iv | project 外に及ぶ効果 | **何回走らせても聞く**。しかも `approved/` に**エントリが作られない** |
| v-a | 同じ手順を**別のストア**に向ける | **また聞く**（= (i) が本当にストアを読んでいる証拠） |
| v-b | PostToolUse を**省く** | **また聞く**（= pending は承認ではない） |
| — | `Deny` は何回走らせても `Deny` | 降格されない |
| — | 展開を含むコマンドは記録されない | `approved/` は空のまま |

`TempDir` を使っていないのは意図的である: **`/tmp` は blastguard の安全 root** なので、
その下に作った project には「外側」が存在せず、対照 (iv) が書けない。`CARGO_TARGET_TMPDIR`
（`target/` の下）は root ではないので内外の区別が生き残る。

### 置き場所

`~/.blastguard/approvals/{pending,approved}/`。`BLASTGUARD_APPROVALS_DIR` で上書きできる。
この環境変数は利便のためではなく、**対照 (v-a) を書くために必要**である。
エントリは 1 承認 1 ファイル（index ファイルにしないのは、並行セッションが同じストアを
共有する前提だと lock が必要になり、その lock の失敗が全 read を `Undetermined` に
落とすため）。書き込みは temp + rename なので、読み手が半端なエントリを見ることはない。


## どうして必要か

エージェントによるコーディングでは、`rm -rf`・`git reset --hard`・`git clean -fdx`・
単一 `>` での上書きといった一手が、コミット前の作業や巨大なディレクトリを一瞬で消し
飛ばす。これらは取り返しがつかず、しかもツール呼び出しの中に紛れて流れてくるため、
人間が毎回目視で止めるのは現実的でない。

blastguard はこの「破壊的だが不可逆な少数のパターン」だけを実行前に遮断する安全網に
徹する。判定は純粋関数で決定論的に行われる: **入力が空**、または**対象外のツール**
（＝判定対象が無いと確定できたケース）は黙って allow（exit 0、出力なし）だが、
**検出器内部で panic が起きた場合は判定不能であり、allow ではなく deny に解決する**
（`crates/blastguard/src/main.rs` の `analyse` が `std::panic::catch_unwind` で panic を
捕捉し `Decision::deny(INTERNAL_ERROR_REASON)` を返す）。これは
`Decision::{Allow, Deny, Ask}` の三値設計（`src/model.rs`）を保つための挙動であり、
「判定できなかった」を「安全である」に丸め込まない。`analyse` の外側（stdin 読み取り・
パース・承認メモリ参照・判定 JSON の出力）で起きた panic も判定経路上の panic であり、
`main.rs` の `run_verdict_guarded` が捕捉して **exit 2（PreToolUse のブロック）** に
解決し、panic メッセージを stderr に出す。0.2.75 より前はここが
`harness_core::hook::run_hook`（panic を握って exit 0 ＝ allow）で、stdout を閉じた状態で
deny を出力しようとすると EPIPE で panic し、そのまま allow になっていた（backlog 70883137）。
exit 2 を使うのは、panic したのが stdout 書き込みそのものでありうるためである。
広く構えすぎて通常作業を妨げるより、明確に危険なものだけを確実に止めることを優先
している。

**「入力が不正」はこの黙って allow の側ではない**（2026-08-02 の是正。この節は以前
「入力が空 / 不正 … は黙って allow」と書いていた）。stdin が**非空なのに読めない**、
または**判定対象のツールなのに operand（`tool_input.command` / `file_path`）が読めない**
のは、「判定対象が無いと確定できた」ではなく「**判定できなかった**」である。前者と
後者を同じ出力に写すと、blastguard は自分が「検査した」のか「検査できなかった」のかを
下流から区別不能にする。したがってこの2つは `Decision::Ask`（＝
`src/model.rs:9` の言う *コマンドについての判定ではなく、判定を推測することの拒否*）を
返し、人間が答えられない環境では `hardened()` が deny へ倒す。**空 stdin と対象外の
ツールだけが黙って allow のまま**であり、これは意図された permissive 仕様である
（対象外ツールまで巻き込むと Read / Grep のたびに prompt が出る）。

## 既知の high-frequency deny（backlog ba72dc46 / cd99fa2c の判定記録）

> **現状（このセクションの下の本文は 2026-07-23 時点の歴史的記録であり、両ルールとも
> その後変わっている。行番号も現在のソースとは一致しない）**:
>
> - **truncating-redirect**: もはや一律 deny ではない。順に、保護パスは `ask`・
>   システムディレクトリは `deny`（文字列と、カーネルが実際に着地させる実パス —
>   存在する最深の祖先を canonicalize したもの — の両方で判定。symlink 経由の
>   `/etc` 新規作成も deny。backlog 2287ebae。`>>` も同じ）、**対象が存在しない**
>   なら allow（ただし実パスが解決できないなら `ask`）、セッションの安全
>   ルート内の git 作業ツリーで `git status` が答えたなら（追跡・変更あり・**未追跡**を
>   問わず。2026-09-18 の operator 裁定）allow、git 作業ツリー外で実 `/tmp`・`/private/tmp`
>   （`$TMPDIR` は含まない）の厳密に内側にある既存ファイルなら allow（2026-10-28 ユーザー裁定。
>   glob・展開・`.git` 成分・保護パス・symlink・`..`・上位ディレクトリの `.git`・ハードリンク
>   2 以上・IO エラーのいずれかがあれば従来どおり。`temp_disposable_redirect_target`）、
>   安全ルート内なら `ask`（headless では
>   deny）、それ以外・probe 失敗は `deny`（`src/detect.rs` の切り詰めリダイレクト
>   アーム、`src/reversible.rs` の `probe`）。D1（`/tmp` prefix の allow 例外）は
>   撤去されたままである。
>   0.2.150 以降（backlog 1fd5a731）、`>` / `>>` の走査は、コマンド全体が実質
>   1 つの**引用付き区切り**の here-document（`<<'EOF'`・`<<"EOF"`・`<<\EOF`）で、
>   読み手が `cat`・`tee`・`git commit -F -`（`|`・`;`・`&` なし、本文が閉じている、
>   後続は空行かコメントのみ）のとき、opener の書き込み先に関わらず本文を読まない。
>   シェルはその本文中のリダイレクトを実行しないため、本文に
>   `/// corrupt => \`Err\`` を含む `cat > src/x.rs <<'EOF'` が ``> `Err` `` として
>   deny されることはもう無い。opener 自身の書き込み先は上の順で判定し、他の全ルールは
>   本文を読む。引用無しの区切り・閉じていない本文・インタプリタ/シェルの読み手・
>   here-document の後のコマンドがあれば従来通り本文も走査する
>   （`src/detect/heredoc.rs` の `redirect_view_without_quoted_here_document_body`）。
>   例外（user ruling 2026-11-08、issue #1602）: 引用付き区切りの本文を `cat`/`tee` が**全て**非 shell の
>   コードファイル（`.rs`・`.go`・`.c`・`.ts`・`.js` 等。`.sh`・拡張子無し・`.py` は含まない）へ書き、
>   後続行が `ls`・`cat`・`wc`・`grep` 等の閉じた一覧のコマンドだけ（書いたファイルを実行・source・build
>   しうるものが無い）なら、後続コマンドがあっても本文は shell 行として走査しない
>   （`non_shell_code_file_here_document`。`cat > x.rs <<'EOF'` / `` ` `` / `EOF` / `ls` は allow）。
>   `cargo test`・`sh x.rs` 等が後続にあれば従来通り本文も走査する。
>   例外（user ruling 2026-11-08 / 2026-11-17、backlog 87661417）: 引用付き区切りの本文を `cat`/`tee` が
>   `.py` ファイルへ書くとき、本文は shell 行ではなく Python として判定する（`python_file_here_document`。
>   後続行は shell として判定し、書いたファイルを `python3 x.py`・`python3 -m pytest x.py` 以外で参照すれば本文も shell として判定する）。
>   引用付き本文は前後にどんなコマンドがあっても data であるため、opener 行で読み手の前に `&&`・`;` で
>   つながるコマンドがあっても、shell パーサ（`heredoc_data::python_file_reader_start`）が「heredoc は
>   1 つだけ・読み手はトップレベルの `cat`/`tee`・その前のコマンドは全て inert（`true`・`echo`・`cat`・
>   `grep` 等の閉じた一覧か、`s` 置換だけの `sed`。リダイレクトはリテラルパスへの出力だけ）・ループや
>   `|`・`||`・`&`・サブシェル無し」を示せば同じく Python として判定する（`true && cat >> x.py <<'X'`・
>   `sed -e 's/a/b/' f > x.py && cat >> x.py <<'X'` の本文行 `"cp notes.txt /etc/hosts",` は allow）。
>   前のコマンド自体は従来通り全 shell 規則で判定する。行頭の `cd <リテラル>` は従来通り外すが、
>   それ以降の `cd`・`X=1`・`find`・`awk`・未知の語など inert でない前置コマンド、前の行の許可外の
>   コマンド、またはパーサが読めない行では従来通り本文を shell 行として走査する。
>   例外（backlog ffce9c59）: 読み手が `git commit -F -` で区切りが引用付きのとき、opener 行の
>   `|`・`;`・`&&`・`||` 以降（`2>&1 | grep …; git log -1` 等）は git の stdout を受けるか本文を
>   見ない別コマンドなので、本文は data として全ルールから外す。後続部分は本文から独立した
>   コマンドとして従来通り判定する（`<<'EOF'; rm -rf /etc` は deny）。`&`・`|&`、`$`・backtick・`\`、
>   `cat`/`grep`/`egrep`/`fgrep`/`head`/`tail`/`wc` 以外の pipe 先や `<`/`>`/`(`/`)` を含む pipe 段が
>   あれば従来通り本文も走査する（`git_commit_reader_before_tail`）。
>   backlog 3ab6109f の修正以降、`git commit -F -` の `--trailer`・`--author` の値だけは
>   未確定の語（`"Condukt-Task: $TASK_ID"`・`--author "$AUTHOR"`・`--trailer=…`）でもよく、
>   その本文は AST 段（`heredoc_data`）が opener の `$` の扱いに関わらず全ルールから外す。
>   値のテキストにコマンド置換（`$( )`・backtick）や `<( )`・`>( )` があれば不可（本文を残す）。
>   それ以外の未確定語（裸の `$X` の操作数、`-F` / `--file` の後、`-m`・`--date`・`-c`・`-C`・
>   `--template` の後、未確定のサブコマンド）があれば従来通り本文を残す。
>   本文を外すのは heredoc 段の判定だけで、行の残り（値が分割されてできる語を含む）は従来通り
>   `git_stage` の規則で判定する。`--trailer=$X`・`--author="$X"` のような `=` 結合の綴りは
>   whole-tree staging 規則（option 語の中の実行時展開）で Ask になる。
>   シェル関数を定義する行（`f() { echo hi; }; cat <<'EOF'` …、backlog e79485cb）も AST 段
>   （`heredoc_data`、`analyze_with_function_definitions`）が判定する。引用付き本文は、
>   読み手が本物の `cat`/`tee`/`git` で、行のどこも書き込み先ファイルを後で実行しない間だけ
>   外す。定義した関数名が読み手の語と同じ、関数 body を含むどのコマンドも
>   `eval`・`source`・`.`・`sh -c`・インタプリタ等（program source）を持つ、`alias`・`hash`・
>   `enable`・`shopt`・`setopt`・`PATH` がある、body が書き込み先のパスを名指しする、
>   関数の呼び出しが pipe/リダイレクトの stdin を持つ、のいずれかなら本文を残す。
>   関数 body の「内側」にある引用付き heredoc は決して data として外さない（ユーザー裁定 (a)、
>   2026-11-20）: その読み手の stdout は関数の stdout で、呼び出しが送る先（`f > p.awk` の後の
>   `awk -f p.awk`、pipe、`awk "$(f)"`）は本文からは決まらないため、本文は 0.2.780 と同じく
>   そのまま判定される（`ast::Script::function_body_ranges` が body 内のコマンドを示す）。
>   外し得るのは、どの関数 body の外にある引用付き heredoc だけ（元の FP の形:
>   `f() { echo hi; }; cat <<'EOF'` の本文に `$(f)`）。
>   0.2.388 以降（backlog 0fccf1eb）、`>` / `>>` の書き込み先の語は改行をまたいで読まない
>   （空白・タブだけを飛ばす。`src/detect/redirect.rs` の `skip_redirect_word_gap`）。行末の
>   `>`（改行またはテキスト末尾の直前）は書き込み先を持たず、シェルでは本文データか構文エラーで
>   何も開かないため、書き込み先として数えない。以前は本文を走査する形（`cd D; A && cat <<'EOF'`
>   等）で `>` で終わる本文行（`Co-Authored-By: … <…>`）の次の区切り行が `> EOF` と読まれ、
>   unplaceable な相対リダイレクトとして deny されていた。
> - **code-interpreter-inline-eval**: 「形」での一律 deny は廃止され、プログラム本文を
>   監査する（`analyze_code_interpreter` は `src/detect/interpreter/invocation.rs`、
>   `interpreter_code_verdict` は `src/detect/interpreter.rs`）。破壊的な呼び出し
>   や破壊的なシェル行を含めば `deny`、保護パスを名指しすれば `ask`、
>   `python3 -c "print(1)"` のような無害なものは allow（0.2.59）。stdin からプログラムを
>   読む形（`… | python3 -`、`python3 /dev/stdin`、here-doc）は判定を拒否する。
>   backlog 7eb86bb3 の修正以降、リーダーへ流し込む**ブレースグループ**
>   （`{ echo 'echo hi'; } | bash`、`{ echo a; echo b; } | bash`）は、メンバーが全て
>   素の `echo` か静的に評価できる `printf` で、区切りが `;`・改行・`&&` だけのとき、
>   メンバー出力の連結をプログラムとして読む（連結・各メンバーのリテラル・`printf`
>   の方言ごとの読みを全て判定するので、有害な文字列は従来どおり deny）。`cat f`・
>   引用なしの展開・リダイレクト・入れ子のパイプ/グループ・`||`・`&` を含むものは
>   従来どおり ask（`src/detect/payload/brace_feeder.rs`、`src/detect/ast/support.rs`
>   の `brace_group_stdin`）。
>   同じ修正で、そのグループがサブシェル `( … )` や `if`・ループ本体の中にあっても
>   連結したプログラムを判定する: パイプ前段が「`|` 直前の単一の単純コマンド」では
>   ないリテラル stdin（＝ブレースグループの出力）をシェルが読むとき、Table B.5 層が
>   本文を `<shell> -c '<本文>'` として検出器全体で判定する（以前は B.5 層が効果の判定を
>   旧層に任せ、旧層はその位置のグループを読めず最後のメンバーだけを読んでいたため、
>   `( { printf 'rm -rf /e'; printf 'tc'; } | bash )` が allow になっていた）。同じ形で
>   perl / ruby / node が読む場合は判定不能（ask）、python は S5 が読む
>   （`src/detect/ast/b5.rs` の `piped_by_compound_stage` / `compound_fed_body`）。
>   rule id も所見に応じたもの（例: `rm-recursive`）になる。
>   0.2.782 以降（backlog b838630f）、`-c PROG` の本文の中で自分の stdin を
>   リダイレクトせずに stdin からプログラムを読むシェル（`bash`・`bash -s`・`sh -`）は、
>   外側のシェルの stdin を読むものとして判定する（子プロセスは stdin を継承する）。
>   `bash -c 'bash' < /tmp/payload.sh`・`sh -c 'sh' 0< f`・`bash -c 'bash' <> f`・
>   `env bash -c 'bash' < f`・`zsh -c 'bash -s' < f`・入れ子の `-c` は、
>   `bash < /tmp/payload.sh` と同じく中身の見えないファイルをプログラムとして読むので
>   判定不能（ask）。外側の stdin がリテラル（here-string・here-doc・`echo … |`）なら
>   その本文を `<shell> -c '<本文>'` として検出器全体で判定する。外側の stdin が
>   継承のまま（トップレベル）なら従来どおり B.5 の意見なし。`bash -c 'cat' < f`・
>   `bash -c 'echo hi | bash' < f` は対象外（`src/detect/ast/b5.rs` の `inherited_stdin`）。
>   0.2.792 以降（backlog 40dc52c0、ユーザー裁定 2026-11-20 option A）、出力がコマンド行
>   だけで決まる**生成パイプライン**をプログラムとして読む: 先頭が `echo`（決定できる語のみ・
>   オプションなし・バックスラッシュなし）か `seq`（符号なし10進リテラル 1〜3 個）で、後段が
>   オペランドもオプションもない `cat` / `sort` の 1 本のパイプライン（`sort` は全行が数字のみ
>   か全行同一のときだけ。それ以外はロケールで順序が変わるので判定不能のまま）。二重引用符内の
>   `$( )` は、中身が同じ形なら出力（末尾改行を除く）に置き換える。`bash <(echo hi | cat)`・
>   `bash <(seq 10 | sort)`・`bash <(echo "$(echo hi)")`・`echo hi | cat | bash` は計算した
>   本文を判定して allow、`bash <(echo 'chmod 777 /etc/hosts' | cat)` は deny。前提は
>   「ユーザーのトップレベル行」「そこから判定中のテキストに至るまでのすべての派生テキスト」
>   「判定中のテキスト」のどれもが関数定義・代入を含まず、
>   `echo` / `seq` / `cat` / `sort` とシェル・インタプリタ以外のコマンドを含まないこと
>   （`src/detect/payload/determined_output.rs` の `resolution_fixed`）。この値は利用者の行から
>   始め、派生テキスト（b5 / S5 の再入、`eval`・`bash -c` の本文、`$( )`、xargs、Python の
>   `system()`）ごとに**狭める方向にだけ**更新し、広げない（`src/detect/readings.rs` の
>   `chain_names_fixed`、`detect_bash` で狭める `Ctx::names_fixed`）。そのため
>   `cat(){ echo 'chmod 777 /etc/hosts'; }; eval 'echo hi | cat | bash'` や、0.2.797 以降は
>   中間の本文で名前を束縛し直す `bash -c 'PATH=/tmp/x:$PATH; bash -c "echo hi | cat | bash"'`
>   （`hash -p`・関数・`export -f`・`alias`・`enable -n`・`IFS=` も同様）は ask のまま。
>   それ以外の生成元・フィルタ・オプション・ファイルオペランド・決定できない語（引用なしの
>   `$( )`、バッククォート、`$N`）は従来どおり ask（`src/detect/ast/b5.rs` の
>   `determined_delivered_program`）。
>   0.2.481 以降（backlog 2026-11-13）、監査するプログラム本文（`-c`/`-e` の引数、
>   `sh -c`・`eval`・`xargs` の内側、here-string・プロセス置換）は、空白で割ったトークンを
>   空白 1 個で繋ぎ直したものではなく、**コマンド行の原文から読んだ引数そのもの**
>   （改行・連続空白を保つ。`src/detect/payload.rs` の `faithful_tail`）である。以前は改行が
>   空白に潰れ、`python3 -c "import os # x<改行>os.chmod('/etc/…',0)"` の `#` コメントが
>   次行の呼び出しを飲み込んで allow になっていた。原文が読めず、かつ語が複数トークンに
>   またがる（＝区切りが失われた）ときは allow せず ask に倒す（`word_separators_lost`）。
>   0.2.491 以降（backlog 6cac93af 第 4 ラウンド）、その語の quote 除去は POSIX の行継続に従う
>   （`src/detect/words.rs` の `first_shell_word`）。unquoted か double quote 内の
>   バックスラッシュ＋改行は取り除き（`python3 -c "o\<改行>pen('/etc/hosts','a')"` は python が
>   受け取る `open('/etc/hosts','a')` として判定する）、single quote 内（`$'…'` 内も）では
>   そのまま残す。バックスラッシュの付かない本物の改行は繋がない。
>   0.2.522 以降（backlog e4523bfd、spec blastguard-comment-collapse-residual R1/R2）、
>   未知の wrapper の後ろの行（`myrunner python3 -c "…"`）も原文から読む（原文が読めず区切りが
>   失われたときは ask。`src/detect/payload.rs` の `reanalysis_text`）。0.2.525 以降、`env -S` の
>   引数は env 自身の分割規則（GNU coreutils と FreeBSD/macOS の共通部分: 空白類の連続で区切る、
>   `'…'`・`"…"`、`\n` `\t` `\"` `\\` などのエスケープ、`\_`、`\c`、語頭の `#`）で argv に分割し、
>   `env <argv…>` として判定する（`src/detect/executors.rs` の `env_split_argv` /
>   `env_split_string_verdict`）。規則で確定できないもの（`$`／`${VAR}`、未知のエスケープや
>   `\<空白>` のように実装で結果が違うもの、閉じない quote、shell 側の展開）は ask
>   （subagent では deny）。従来の「引数を shell の文字列として読む」判定も追加の読みとして残す。
>   `env -S 'ls   -la'` は `ls -la` に分割されて allow。
  0.2.535 以降（backlog a66c115c）、Python が読む program（`python3 -c`・here-string・stdin の here-document・
  `.py` に書いて実行するもの）は、CPython と同じく `\r\n` と裸の CR を改行に変換してから読む
  （`src/detect/interpreter/python_file.rs` の `python_newlines`）。CPython は CR で `#` コメントを終えるので
  （3.12.11 で観測）、以前は `python3 -c "import os # x<CR>os.chmod('/etc/hosts',0)"` の chmod をコメントの
  一部と読んで allow にしていた。今は deny。一重引用符の文字列内の CR は CPython でも SyntaxError なので、
  LF の同形と同じく「字句解析できない」ask になる。ruby・perl・sh の `#` コメントは CR で終わらない（観測）ので、
  それらの読みは変わらない。
>   0.2.483 以降（backlog 6cac93af）、プログラムが**書き込むか**（パスリテラルへの
>   回復可能性／システムディレクトリ判定を起動するか）は、`'w'` 系の綴りの列挙ではなく、
>   `open(` 系呼び出し（`open`・`io.open`・`codecs.open`・`os.fdopen`・`pathlib.Path.open`・
>   Node の `fs.open`/`openSync`・Ruby の `File.open`・Perl の 3 引数 `open`）のモードを
>   構文的に読んで決める（`src/detect/interpreter/open_mode.rs`）。リテラルのモードが
>   `w`・`a`・`x`・`+`（または Perl の `>`）のいずれかを含めば書き込み、静的に決まらない
>   モード（変数・式・`*args`/`**kwargs`）は書き込みとみなし（判定不能は制限側）、
>   モード無し・読み取り専用モード（`'r'`・`'rb'`・`'rt'`）は書き込みではない。`os.open` の
>   フラグは、全項が読み取り専用フラグ（`O_RDONLY`・`O_CLOEXEC` 等）でない限り書き込み。
>   モード／フラグ位置の整数は `0` 以外なら書き込み。0.2.485 以降、呼び出しは「名前・
>   任意の空白（改行含む）・`(`」で認識し（`open ('/etc/hosts','a')`）、モードを取る
>   ファイルクラス（`FileIO`・`ZipFile`・`GzipFile`・`TarFile`・`BZ2File`・`LZMAFile`）と
>   `shelve`/`dbm` の `open` も同じ規則で判定する（dbm のフラグは `'r'` だけが読み取り、
>   `shelve` の既定 `'c'` は書き込み）。名前 `open` の呼び出し以外の出現（`from io import
>   open as o`・`from os import open`・`o = open`）があればプログラム全体を判定不能＝
>   書き込みとみなす。0.2.489 以降、Python と確定したプログラム（`exec`/`eval`/`getattr`
>   等の動的実行の印も f-string も無いもの）は Python の字句解析器で読み、文字列・`#`
>   コメント中の `open` は数えない。コード中のトークンに非 ASCII 文字があれば（全角
>   `ｏｐｅｎ` は Python が NFKC 正規化で `open` にする）判定不能＝書き込みとみなす。それ
>   以外のプログラム本文は字句解析せずに走査し、どこかに非 ASCII の文字・数字があれば
>   判定不能とする。これにより `open('/etc/hosts','a')`・`'r+'`・`'x'`・`mode='a'` も `'w'` と同様に deny
>   される。`Path.write_text` や Node の `appendFileSync` はこの規則の対象外（未対応）。
>   0.2.523 以降（backlog f6dbff5b）、Python が読むプログラム（`python3 -c`・stdin から読む
>   プログラム）の path 変更系呼び出し（`os.chmod`/`os.lchmod`/`Path.chmod()`・`os.chown`/
>   `os.lchown`/`shutil.chown`・`os.remove`/`unlink`/`rmdir`/`shutil.rmtree`・copy/move/rename の
>   転送先・`os.truncate`）は、path 引数を文字列トークンの一致ではなく静的評価で解決して
>   判定する（`src/detect/interpreter/python_semantics.rs` の `path_mutation_verdict`）。Python は
>   隣接する文字列 literal を連結するので `os.chmod('/''etc/hosts',0)` は `/etc/hosts` の
>   chmod として system-harm deny になる（以前は `'/'` と `'etc/hosts'` のどちらもシステム
>   ディレクトリではないため allow だった）。`os.chmod('a' 'b',0o644)` のような repo 相対は
>   allow のまま。path を静的に解決できない呼び出し（`os.chmod(sys.argv[1],0o755)`）は ask
>   （人間が答えられない場では deny）。0.2.526 以降（backlog 17d985f1）、同じ判定が
>   `open(p,'w')`・`Path.open('w')`・`write_text`/`write_bytes`・`touch`・`symlink_to`/
>   `hardlink_to` にもかかり、pathlib method は **receiver** を `/`・`joinpath` 込みで解決する:
>   `(Path('/etc') / 'hosts').write_text('x')` と `Path('/etc').joinpath('hosts').write_text('x')`
>   は `/etc/hosts` への書き込みとして deny、`(Path('build') / 'x').write_text('y')` は allow。
>   引数 1 個（位置引数か `target=`）の `.replace(…)`/`.rename(…)` は `Path.replace`/`Path.rename`
>   として**転送先**を `: > dst`、receiver を `rm src` として判定する
>   （`Path('/tmp/y').replace('/etc/hosts')` は deny、`Path('a').replace('b')` は allow、
>   引数 2 個の `s.replace('a','b')` は対象外）。receiver・転送先が解決できない
>   （変数 receiver の `p.write_text(..)`・1 引数の `x.rename(y)` 等）ものは ask。
>   0.2.542 以降（backlog c8bf27ea、`src/detect/interpreter/python_semantics/method_refs.rs`）、
>   これらの callable を直接呼び出し以外で使う形も判定する: unbound の
>   `Path.replace(Path('/tmp/z'), '/etc/hosts')`（第 1 引数が receiver）、
>   `w = Path('/etc/hosts').write_text; w('x')`、`Path('/etc/hosts').write_text.__call__('x')` は
>   直接呼び出しと同じく deny、`w = Path('build/x').write_text; w('y')` と
>   `Path.replace(Path('a'), 'b')` は allow。それ以外の参照（引数・container・別名への受け渡し・
>   literal 名の `getattr`/`methodcaller` 等）は receiver が解決できればその path で判定し、
>   できなければ ask（`str.replace`・`'a'.replace`・`webbrowser.open` は対象外で allow のまま。
>   receiver が解決できない `args.replace` のような同名の属性読み出しは ask になる）。
>   0.2.544 以降（backlog 67219006）、解決した書き込み先が shell の redirect 規則で特定できない
>   もの（payload に `cwd` が無いときの相対 path、`$`・backtick を含む path）は deny ではなく
>   保留 ask（人間が答えられない場では deny）: `python3 -c "open('a/b','w')"`（cwd 無し）は
>   ask。system directory・保護 path への書き込みと、同じ program の他の deny は従来どおり
>   deny が優先する。shell の `echo x > a/b`（cwd 無し）は deny のまま。
>   束縛を「呼び出し時に判定する別名」として扱うのは module 直下（行頭 column 0）の単純代入で、
>   名前が直接呼び出し以外に現れないときだけ。class 属性（`class C:` 本体の
>   `w = Path('/etc/hosts').write_text` → `C.w('x')`）・`self.w =`・subscript・連鎖/tuple/
>   注釈付き/augmented の代入先・関数 local は参照として判定する（`/etc/hosts` なら deny）。
>   `zipfile.ZipFile(..)`/`tarfile.open(..)` の結果（とそれだけで束縛された名前）の `.open` 等は
>   path method ではないので allow、`map(open, ['a.txt'])`（literal だけを 1 引数で開く＝読み込み）は
>   allow、`map(os.remove, [...])` は各 literal の `rm` として判定、それ以外の `map` 形や
>   `from zipfile import ZipFile` の綴りは ask のまま。

当時、overwatch の continuous-audit 再発トラッカー（`overwatch violations --json`）が
`blastguard:truncating-redirect` と `blastguard:code-interpreter-inline-eval` を
systemic（高頻度再発）として検出した（件数は測定点が記録されていないため削除）。**大半は調査の結果、誤検知ではなく意図通りの
設計と判定し、コードは変更していない**（2026-07-23 判定）。ただし
truncating-redirect については、この判定と並行して**別種の純粋なバグを1件発見し
修正した**（下記参照、v0.2.11）。

- **truncating-redirect**: `crates/blastguard/src/detect.rs:373-379` は
  `/dev/null` / `/dev/stdout` / `/dev/stderr` / 認識済み設定ファイル以外への
  すべての `>` 系切り詰めリダイレクトを deny する。実際の発火ログ
  （`overwatch/violations.jsonl`）を見ると、原因の大半はエージェントが
  scratchpad ディレクトリ配下（例:
  `/tmp/claude-.../scratchpad/rid.txt`）へ出力を書き出そうとした一手である。
  一見「scratchpad なら安全では」と思えるが、同ファイル `:398-413`（D1 コメント）に
  この exact な例外を過去に実装し、`..` を含むパス（`/tmp/../etc/hosts` 等）が
  `exclude::normalize` では解決されないため prefix チェックをすり抜け、**リダイレクト
  ルール全体を無効化するバイパス**になっていたと記録されている。既に一度
  実装して撤去された安全なはずの近道であり、再導入しない。回避策は `>>`
  （追記）・`2>&1` 等の fd 複製・`/dev/null` を使うこと。
  - **v0.2.11 で修正した別件のバグ**: 上記の意図的トレードオフとは別に、
    `$(cmd 2>/dev/null)` のような command substitution 内の redirect が
    誤って deny されるケースを本セッション自身で観測した（この session の
    `> /dev/null)` 発火）。原因はターゲットトークン抽出（`redirect_targets`,
    `:580-589`）が `)` を区切り文字として扱っておらず、command substitution を
    閉じる `)` がターゲット文字列に混入して `/dev/null)` という別物になり、
    `redirect_target_is_safe` の完全一致に失敗していたこと。これは D1 の
    トレードオフとは無関係の純粋なトークナイズ漏れと判断し、`)` を区切り文字に
    追加して修正した（`cargo test -p blastguard` green）。
- **code-interpreter-inline-eval**: `:948-1009`, `:1572-1576` は
  `python`/`perl`/`ruby`/`node`/`php`/`lua`（バージョン付きも含む）が
  `-c`/`-e`/`-r`/`-p`/`--eval`/`--print` 等の inline-eval フラグと共に呼ばれた
  場合を無条件に deny する。ペイロードの中身（読み取り専用か破壊的か）は見ない。
  これは意図的: inline のコード片が実際に安全かどうかを構文的に判定するには
  ペイロードの意味解析が要るが、`os.system`/`subprocess`/`exec`/難読化された
  呼び出し等でいくらでも迂回できるため、「見た目安全」ヒューリスティックは
  上記 truncating-redirect の D1 と同種の脆弱な近道になる。**スクリプトファイル
  経由の実行は禁止されていない** — `is_inline_eval_flag` は `-c` 等のフラグにのみ
  マッチし、`python3 script.py`（フラグ無しのスクリプト実行）は対象外
  （`:986-987` のコメント参照）。複雑な処理が必要なら Write ツールでスクリプトを
  書き出してから引数無しで実行すればよく、コードも可視化される。
  - **v0.2.12 で追記した具体例**: この判定の妥当性を、本セッション自身で観測した
    実発火例で裏付ける。次の `python3 -c` 呼び出しは、transcript ファイルを開いて
    `json.loads` でパースし、マッチした行番号を `print` するだけの read-only スクリプト
    だったが、`is_inline_eval_flag`（`:1007-1020`）はペイロードの中身を見ないため
    無条件に deny された:
    ```
    python3 -c "
    import json
    lines = open('....jsonl').readlines()
    for i, l in enumerate(lines):
        if 'inline-eval flag can run' in l:
            ...
            print(i, tool_use_id)
    "
    ```
    一見「read-only スクリプトまで一律ブロックする過検知」に見えるが、構文だけから
    「本当に read-only か」を判定する信頼できる方法は無い —
    `import os; os.system(...)` や `eval(...)`、難読化された文字列結合を同じ `-c`
    引数内に混在させれば、静的な字面判定は容易に迂回できる。したがってこの一手も
    truncating-redirect の D1 と同種の「意図的な false positive の許容」と判断し、
    コードは変更しない。回避策は本セッションでも実際に採った通り、`jq`/`grep` 等の
    専用ツールを使うか、Write でスクリプトファイルを書き出して引数無しで実行すること。

## ライブラリとしての再利用

`src/lib.rs` は同じ検出ロジックを他クレートへも公開している（純粋関数・I/O なし）:
specguard の forge は LLM が生成した `test_cmd` を `sh -c` に渡す前に
`detect::detect` で検証し、condukt の verifier も同じ方法で破壊的な verify コマンドを拒む。

ここにあった段階的な risk / reversibility 分類器（`classify`）と diff-level のリスク信号
（`diffrisk`）は、2026-11-17 に `riskgrade` crate へ移設した（ユーザー裁定: blastguard は
コマンド安全性の判定だけを持つ）。詳細は `crates/riskgrade/README.ja.md`。riskgrade は
ローカル破壊の判定に引き続き `detect::detect` を再利用する。

## どう使うか

プラグインとして導入すれば、追加の起動操作は不要。slash command は持たず、
**フックとして自動配線**される。`hooks/hooks.json` が PreToolUse に登録されており、
`Bash|Edit|Write|MultiEdit|NotebookEdit` にマッチした呼び出しのたびに
`${CLAUDE_PLUGIN_ROOT}/bin/blastguard` が起動する。

```json
{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash|Edit|Write|MultiEdit|NotebookEdit",
        "hooks": [
          { "type": "command", "command": "${CLAUDE_PLUGIN_ROOT}/bin/blastguard", "timeout": 10 }
        ]
      }
    ],
    "PostToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          { "type": "command", "command": "${CLAUDE_PLUGIN_ROOT}/bin/blastguard record-approval", "timeout": 10 }
        ]
      }
    ]
  }
}
```

PostToolUse 側の `record-approval` は承認の記憶（上記）を昇格する recorder である。
relay の Stop / PostToolUse / PostToolUseFailure hook は 2026-11-17 に別プラグイン
`askrelay`（GATE crate。`crates/askrelay/README.ja.md`）へ移した。

### subagent の Ask は main で裁定する（relay）— enqueue だけが blastguard に残る

裁定（逐語、2026-11-14）: 「sub agentのAskはmainで裁定する」（本機能を統べる裁定）、
「この仕組みはコードで強制する、どうせわすれる」、「gateにそんな例外は追加してほしくない」。

subagent の中では誰も permission prompt に答えられないので、`Ask` は `Deny` に硬化される
（`harden_for_subagent`。この判定は変えない）。blastguard に残るのは次の 2 つだけ:

1. **記録（PreToolUse）** — subagent の Bash の `Ask` が硬化され、かつ main session 自身が
   ask できる（`interactive::ask_available`）とき、`queued` レコード（id `bgr-<12 hex>`）を
   `~/.blastguard/relay/<session_id>.jsonl`（`BLASTGUARD_RELAY_DIR` で上書き）へ
   `harness_core::relay`（`askrelay` と共有する queue 形式）経由で追記し、id を deny 理由の末尾に付ける。
   真の `Deny`（system harm を含む）・main session の `Ask`・headless session の subagent の `Ask` は
   記録しない。記録に失敗しても判定は `Deny` のままで、失敗とその理由を deny 理由に書く（沈黙しない）。
2. **拒否の記録** — main session の Bash `Deny` が queue 済み entry とコマンド・cwd バイト一致なら
   その entry に denied を記録し、deny 理由に `askrelay dismiss <id> --reason "<理由>"` を案内する。

**askrelay が無い・無効でも fail-closed**: `harden_for_subagent` は blastguard に残るので、
subagent の `Ask` は `Deny` のままである。失われるのは main session の Stop を止めるリマインドだけ。
queue のパス・`BLASTGUARD_RELAY_DIR`・`bgr-` id 接頭辞・JSONL 形式は変えていない。
Stop / mark-executed / mark-relayed / dismiss の手順は `askrelay` の README を参照。

`bin/blastguard` はホストの OS / アーキテクチャに合う `blastguard-<os>-<arch>` を
exec する POSIX-sh ランチャである。**該当プラットフォーム向けの同梱ビルドが無い場合は
stderr に警告を出したうえで「評価していない」旨の PreToolUse 判定を出力する**
（`crates/blastguard/bin/blastguard` 参照）: `BLASTGUARD_ASK=always`、または
`auto`/未設定で `CLAUDECODE=1` かつ `CLAUDE_CODE_ENTRYPOINT=cli` のとき `ask`、
それ以外は `deny`（`interactive::ask_available` と同じ方針）。黙って exit 0 する
（＝allow）ことはない（以前はそうしており、この README もそう書いていた）。API キーは
不要で、**フック + 同梱バイナリだけで完結する subscription-native** な構成である。

CLI 表面は最小限で、stdin を触る前に `--version` / `-V`、`--help` / `-h`、
`--protects`（`src/protection.rs` の PROTECTS / AGAINST / GROUNDS を表示）が短絡する。
サブコマンドは `retro`（事後検証、下記）と `record-approval`（PostToolUse の承認記録）と
`relay ...` サブコマンドは `askrelay` へ移った（上記）。
環境変数: `BLASTGUARD_ASK`（ask の可否）、`BLASTGUARD_APPROVALS_DIR`（承認ストア）、
`BLASTGUARD_RELAY_DIR`（relay queue）、`BLASTGUARD_BLOCK_LOG_DIR`（block log）、
`CLAUDE_PROJECT_DIR`・`TMPDIR`・`HOME`（安全ルートの構築）、`CLAUDE_CODE_SESSION_ID`
（2 度目の deny の台帳）。

ビルド / テスト:

```sh
cargo build --release -p blastguard   # -> target/release/blastguard
make bins                             # 各プラットフォーム向け同梱バイナリを更新
cargo test -p blastguard              # ユニット + 統合テスト
```

### 統合テストの fixture の置き場所（backlog 37955e32）

hook を実バイナリで叩く統合テストの fixture（`git init` / `git worktree add` した repo を含む）は
`tests/support/neutral_base.rs` の `neutral_base()` の下に作る。置き場所は
`$HOME/.blastguard-test-fixtures/blastguard-worktree-root-fixtures/run-<pid>-<nanos>[-n]`
（`BLASTGUARD_TEST_FIXTURE_DIR` を設定すればそれが唯一の候補になり、その下の
`blastguard-worktree-root-fixtures/run-*`）。テストバイナリの実行ごとに `create_dir` で一意に作る。

- **`target/` には置かない**: worktree の `target/`（無視されたビルド出力）に入れ子の `.git` が残ると、
  forced な `git worktree remove` の検査が正しく Ask（subagent では Deny）になり、その worktree を撤去できなくなる。
- **safe root にも置かない**: `/tmp`・`/private/tmp`・`/var/tmp` は temp safe root、`$TMPDIR`
  （macOS は `/private/var/folders/...`）は temp root かつ削除原則上のシステムディレクトリで、
  どちらも fixture の場所が判定を左右する。使用前に実 hook で 2 本の較正（cwd 外の `rm -rf` が厳密に Deny、
  cwd 内の `rm -rf` が厳密に Ask）を通し、通らない場所は panic で拒否する。
- **自己掃除**: 各実行はプロセス終了時（`atexit`）に**自分の** run ディレクトリだけを消す。
  `symlink_metadata` で実ディレクトリ（symlink でない）かつ正準パスが作成時と一致する場合に限る。
  失敗は stderr に出すだけで、panic せず、他は何も消さない。
- **prune**: 実行開始時、専用ディレクトリ `blastguard-worktree-root-fixtures` の**直下**にある
  `run-*` のうち、実ディレクトリ（symlink・非ディレクトリは skip）で 24 時間更新が無く、正準パスが
  `<正準な専用ディレクトリ>/<名前>` と一致するものだけを消す（kill されて自己掃除できなかった実行の残骸）。
  疑わしいものは消さずに skip する。`remove_dir_all` はツリー内の symlink を辿らない。
- git repo を作らない一部のテストは引き続き `CARGO_TARGET_TMPDIR` 配下に scratch を作る。

## 事後検証（`blastguard retro`）

実装は 2026-11-17 に overwatch へ移設した（`crates/overwatch/src/retro.rs`＝`overwatch::retro`）。blastguard に残るのは CLI（`blastguard retro`、挙動は不変）と reason→rule id の表（`blastguard::rule_id::rule_id`）で、表は `overwatch::retro::scan_dir` へ関数引数として注入する。blastguard が既に overwatch に依存しているため、overwatch から blastguard へは依存できない。

ゲート自身のログは「ゲートが何を言ったか」しか答えない。ゲートが割に合っているかを
決めるのは次の問いである — **止めた操作は本当に起きなかったのか、それとも人間が
承認して結局実行されたのか**。承認は violation store に痕跡を残さないので、この失敗
モードは従来まったく見えなかった。

`blastguard retro` は Claude Code の transcript 内の PreToolUse 判定と、同じ
`toolUseID` の `tool_result` を突き合わせてこれに答える。

```sh
blastguard retro                              # cwd から対象プロジェクトを推定
blastguard retro --project /path/to/repo
blastguard retro --dir ~/.claude/projects/-path-to-repo
blastguard retro --list                       # 介入ごとに 1 行
blastguard retro --rule-id rm-recursive       # 1 ルールに絞った一覧（--list を含意）
```

`--list` なしではルール別の件数表を出す。未知の引数・値の欠けたフラグは exit 2。

介入ごとに三値の outcome が付く — `executed-anyway`（人間が yes と答えた＝その回
ゲートは何も阻止していない）／ `not-executed` ／ `unknown`。**`tool_result` が無い
ことを阻止として数えない**: 途中で放棄された turn や切り詰められた transcript が、
そのままゲートの見かけ上の価値を水増しするため。

PreToolUse JSON を出さず非ゼロ終了で止める script ゲート（`guard-maintree-bash.py`
等）も解析対象に含む。母集団を blastguard 専用にすると「止めたゲート」の比較が
成立しないため。

transcript を1件も読めなかった場合は空の表ではなく `UNDETERMINED` を出して **exit 2**
にする。「測れなかった」が「問題なし」として描画されるのは、このクレート自体が消す
ために存在する fail-open そのものである。

**主張しないこと**: 承認は「その回このゲートが何も阻止しなかった」ことだけを立て、
止めたのが誤りだったことは立てない。また、言い換えて再実行された迂回は検出できない
ので、阻止件数は**上限**である。この2つの但し書きは数字と同じ出力に必ず同梱される。

### `retro` で 0.2.44→0.2.49 の効果は測れない（測り方も併記する）

`retro` は**履歴**を読む — transcript に既に書かれた判定である。コードを変えたあとに
`retro` を再実行しても、変更について何も測っていない。判定アームを変えた効果を見るには、
**記録されたコマンドを新しいバイナリに通し直す**必要がある。

その際 `--list` の出力を入力に使ってはならない。`--list` は command の空白列を squeeze
するが、**改行はこの resolver にとって segment 区切り**である。`BIN=x` 改行 `cd "$SB"` が
`BIN=x cd "$SB"` になると、それは同一 segment の前置代入という**別の構文**になり、
定義上ちがう答えになる。生のコマンドを transcript から `toolUseID` で取り直すこと
（`tool_use` ブロックは hook の attachment より**前**に書かれるので、単一の前方走査では
join できない。ファイルごとに2パスする）。

**実測**（測定日 2026-08-07、測定点 `e306331c`、手順は上記のとおり再判定）:

| | 件数 |
|---|---|
| 記録されていた `unresolvable-command-word` 介入（生コマンドが取れたもの） | 115 |
| 0.2.49 で解決した（この ask を出さなくなった） | **49**（うち 45 は Allow、4 は別の restrictive な ask へ） |
| 依然として同じ理由で ask | 66 |
| **Deny へ移った** | **0** |

Deny が 0 件であることは弱い保証ではあるが事実である — このコーパスに、展開の陰に
隠れた破壊的コマンドは1件も無かった。

事前見積りは 70 だったが、それは「`&&`/`||` より前に literal 代入がある」という
**粗い正規表現**の値であり、出荷した resolver はそれより厳しい。差 21 の内訳:
`export`/`declare` 経由 10（0.2.48 の第二著者監査が塞いだ stale-literal 経路なので
**正しく拒否している**）、`"$D/bin/tool"` のように参照へテキストが貼り付いた head 9
（残る機会。backlog `2fb05132`）、前置代入 1、条件付き 1。
**見積りの数字を実測として転記しない** — この節が置かれている理由がそれである。

## block log — 止めたものは必ず逐語で記録する（ユーザー裁定 2026-11-14）

裁定原文:「…完全なコマンドが残っていないため、これ以上は切り分けられません。というのは
大変愚かなので記録をとること。止めたなら止めた責任をとる」

表示した `Deny` / `Ask`（subagent・headless で硬化した Ask、2 度目で Ask に戻した Deny を含む）は
すべて、overwatch の有無に関係なく blastguard 自身の `~/.blastguard/blocks/blocks.jsonl`
（`BLASTGUARD_BLOCK_LOG_DIR` で dir を上書き、ファイルは `<dir>/blocks.jsonl`）へ 1 行追記する
（`harness_core::blocklog`＝`crates/harness-core/src/blocklog.rs`。2026-11-17 に blastguard から移設し、blastguard は呼び出しのみ持つ）。`Allow` は記録しない。

各行: `v`(2)・`ts`・`blastguard_version`・`session_id`・`agent_id`（subagent 外は null）・
`cwd`（payload 値。不透明な文字列で検査しない）・`tool_name`・`command`（Bash、バイト一致・
切り詰めない）・`file_path`（ファイル系 tool）・`tool_input`（payload の値そのもの）・
`tool_input_capped`・`tool_input_bytes`・`tool_input_sha256`（compact JSON の sha256）・
`decision`（表示した `deny`/`ask`）・`decision_kind`（`deny` / `ask` / `ask-hardened-to-deny` /
`deny-downgraded-to-ask` / `panic-blocked`）・`original_decision`（硬化・2 度目の降格前の検出器の
判定。`deny` / `ask` / `undetermined`〈panic〉。全 `decision_kind` で必ず出し null にしない。headless で
硬化した Ask の 2 度目は `ask`、真の Deny の 2 度目は `deny`。欠落は v1 レコードのみで `deny` を意味しない）・`actor`・`system_harm`・`reason`（表示した文そのもの）・
`rule_id`・`raw_payload`（payload をパースできなかったとき・verdict 経路の panic 時のみ、raw stdin）。

サイズ: `tool_input` の複製だけは compact JSON が 1 MiB を超えると `null`・`tool_input_capped: true`
にする（長さ・hash・`command`・`file_path` は残す）。redaction はしない。ログは `$HOME` 配下の
ローカルにあり、どこにも送らない。

記録は判定が決まった後・表示の前に書く。判定は変えない。書けない（panic を含む）ときは、表示する
理由に `could NOT be recorded` とエラーを付け、stderr にも警告する（記録の欠落を沈黙させない）。
下の overwatch 台帳への記録も従来どおり行う。relay（subagent の Bash Ask を main で再実行させる
queue）とは役割が違い、block log は真の `Deny` と main session の `Ask` も含む全 block を記録する。

## violation 台帳（overwatch）に残る文脈

Deny / Ask は出力（stdout）を出した**後に**1行だけ、overwatch の
`~/.overwatch/<project-key>/overwatch/violations.jsonl` へ追記される（失敗は stderr の
警告のみで、判定は変わらない）。各行は次の任意フィールドを持つ:

| フィールド | 内容 |
|---|---|
| `decision` | 実際に出力した最終判定 `deny` / `ask` |
| `tool` | ツール名（`Bash` 等） |
| `command` | Bash コマンド（そのまま） |
| `target` | Write/Edit/MultiEdit/NotebookEdit の対象パス |
| `cwd` | payload の cwd（そのまま） |
| `actor` | `subagent` / `interactive` / `headless` |
| `system_harm` | system-harm の Deny のとき `true`（Ask は `false`） |

これらを持たない古い行は「未記録＝**不明**」であり、`false` や「該当なし」ではない。
**コマンドはそのまま保存され、秘密情報を含みうる。** 台帳は `$HOME` 配下のローカルにあり、
マスキング（redaction）はしない。

### `blastguard log` — 台帳の読み取り専用一覧

実装は 2026-11-17 に overwatch へ移設した（`crates/overwatch/src/blastguard_log.rs`。`overwatch blastguard-log [OPTIONS]` でも呼べる）。`blastguard log` は同じ引数・同じ出力でそこへ委譲する互換経路として残している。

```
blastguard log [--decision deny|ask] [--rule <id>] [--since <RFC3339|Ns|Nm|Nh|Nd>]
               [--system-harm] [--subagent | --interactive] [--json]
```

カレントディレクトリのプロジェクトの `violations.jsonl` から `source=blastguard` の行だけを
**ファイル順**に出す。stdin は読まず、台帳は変更しない（他 source の行は読み飛ばす）。
`--since` は RFC3339（UTC の `Z` 付きのみ）か「N 秒/分/時間/日前」。

- テキスト: 1 行 1 件、`decision=<v> actor=<v> system_harm=<v> rule=<id> tool=<v> cwd=<v>` の後に
  `command=<v>`（Bash）または `target=<v>`（ファイルツール）が続く。tool が不明な行は
  `command=unknown target=unknown` を両方出す。記録されていないフィールドは `unknown`
  （ただし rule が無い行は `rule=<absent>`。`unknown` という名前の rule と区別するため。`false` / `interactive` / `deny` に推測しない）。
  値はエスケープされる: `\n` `\r` `\t` は 2 文字のエスケープ、その他の 0x20 未満と 0x7f は
  `\xHH`（小文字 16 進）、バックスラッシュは `\\`、C1 制御文字（U+0080〜U+009F）・U+2028/U+2029・
  bidi 制御文字（U+061C、U+200E、U+200F、U+202A〜U+202E、U+2066〜U+2069）は `\u{XXXX}`（大文字 16 進）。
  クォートはしない。これにより 1 件は常に 1 行になり、記録された値が行の表示順を入れ替えることもない。
  **限界**: 値はクォートされず、空白と `=` もエスケープされないため、` key=...` を含む値
  （例: cwd が `/tmp/x command=ls`）は同じ行内の別トークンに見えうる。
  曖昧さのない厳密なパースには `--json` を使う。
- `--json`: 1 行 1 オブジェクト。キーは `ts, rule, decision, tool, command, target, cwd, actor, system_harm`。
  未記録は `null`。
- **フィルタは不明なフィールドに決してマッチしない。** 古い行（コンテキスト欄なし）は
  フィルタ対象の欄が不明なので除外され、除外件数が stderr に `N entries excluded ...` と出る。
- 終了コード: `0` 成功（該当 0 件も成功。台帳が無いときは stderr に `no ledger at <path>`）/
  `2` 使い方の誤り（未知フラグ・値の欠落/不正・不正な `--since`・`--subagent` と `--interactive` の併用）/
  `3` 台帳のパス解決または読み取り不能（stdout は空、stderr にパスとエラー）、
  パースできない行がある（stderr に `line <N>`、読めた行は出力する）、または stdout への書き込み失敗。
- **コマンドはそのまま出力され、秘密情報を含みうる**（台帳は `$HOME` 配下のローカル）。
