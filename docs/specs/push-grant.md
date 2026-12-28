# push grant — main の push に人間発行の grant を要求する（env-confine 第2増分: 60 minutes・main のみ・credential helper）

PLAN task 7（`docs/PLAN-harness-under-short-timelines.md`「不可逆な操作を環境で縛る」）の第1増分。
ユーザー裁定 2026-12-12「凍結して環境で縛る」（`docs/specs/blastguard-policy.md` の「凍結（2026-12-12）」節）。

## 0. 守備範囲（最初に書く限界）

PLAN:74 の一文をそのまま引く:

> 同じマシンの hook は、本気で回避しにいく超人的 AI を止められない。守備範囲は事故（悪意のない誤り）の防止と記録までとする。

本書の仕組みは **事故の防止と記録**であって、悪意ある回避への耐性ではない。「偽造できない」とは主張しない。
主張するのは §3 の条件付き保証と、§4 に列挙した既知の穴だけである。

## 1. 対象

- 共有 remote への `refs/heads/main` の push とその削除だけが grant を要る。fast-forward のみ。
  tag は gate しない（ユーザー回答「main だけ」）。
- 複数 ref の push は **one grant per ref**（gate された ref ごとに 1 つの grant）が要る。gate されるのは main だけなので、
  `--follow-tags` が追加で push する tag ref は grant 無しで push される。
- grant は remote URL（pre-push の第 2 引数。remote 名ではなく、git が渡した URL）・ref・sha に束縛する。
  remote の付け替えや改名は grant を無効にする（名前はモデルが張り替えられるローカル別名のため URL を採った）。

## 2. 発行の流れ（人間が発行する）

1. push が必要なとき、`scripts/push-grant-question.py` が AskUserQuestion の本文（remote URL・ref・sha の要約）を生成する。
2. 人間が AskUserQuestion に答える。`fde ask-record`（AskUserQuestion の PostToolUse）が、この質問の印を認識したときだけ grant を記録する。
   grant が記録されるのは、選ばれた選択肢のラベルが厳密に `push を許可する` のときだけである（旧ラベル `批准する` の回答では grant は発行されない。`APPROVE_LABEL`、`crates/fde/src/ask.rs`）。
   発行側は、実際のモデル呼び出しの証跡（real-model-call proof、`ask.rs` の `model_call_proves_answers` 関数）を持つ payload だけを受け付ける。
3. grant の有効期限は **3600 秒（60 minutes）**。発行側定数（`crates/fde/src/ask.rs`）と同じ値を本書に書く。
4. `.githooks/check-push-grant.py`（標準ライブラリのみ）が pre-push で grant を検査し、無ければ block する。
   判定不能（読めない・パース不能・stdin に ref 行が無い）は block に倒す。

### 2b. 委任発行（`fde push-grant --delegated`、2026-12-13 ユーザー指示。裁定 S7）

人間の AskUserQuestion の経路（上記 1.〜4.。ラベル `push を許可する`）は変えずに残る。それとは別に、
AI が決める経路がある。`fde push-grant --delegated --verdict FILE <remote-url> <ref> <sha>` は、次がすべて成り立つときだけ grant を書く。

- verdict（FILE。target の外に置く）が parse でき、`decision == "push"`、`author` と `verifier` が空でなく互いに異なる文字列、
  `findings` が空でなく全件 resolved（CONFIRMED/UNVERIFIED は空でない `resolution`、REFUTED は空でない `refutation_evidence`）、
  verdict の `remote_url`・`ref`・`sha` が引数と等しい。`refuse` / `ask` / その他は exit 1 で何も書かない。読めない・parse できない verdict は exit 2。
- git の事実（fde 自身が cwd のリポジトリで確認する。判定できなければ exit 2、決定的な no は exit 1）: `ref == refs/heads/main`、
  sha が 40 桁の小文字 hex で全ゼロでない（委任での main 削除は無い）、sha が `git rev-parse refs/heads/main` と一致、
  remote-tracking ref からの fast-forward（`git merge-base --is-ancestor`）。
- URL は `<pw_dir>/.fde/push.toml` の `remotes = [...]` にだけ由来し、引数の URL がその 1 要素と**完全一致**する
  （prefix・host・正規化なし）。リポジトリの設定やグローバル gitconfig は源にしない（モデルが書き換えられるため）。
- **`<pw_dir>/.fde/push.toml` に `remotes = ["<repo url>", ...]`（完全一致の URL）を書く。** これが委任 push を有効にする操作である。
  `push.toml` は fde gate の対象外で、**モデルが書ける**（fde-t23、2026-12-14 ユーザー裁定「push.toml を gate の対象から外す」。
  モデルが remote を増やせることは選択肢に明記して承知されている）。push.toml が無い・`remotes` キーが無い・空リストだと、委任 push は拒否される。
- `push.toml` に `push = "human"` と書くと `fde push-grant --delegated` は exit 1 になる（人間専用に戻す）。キーが無ければ委任、
  ファイルが読めない・値が未知なら人間（制限側）。`push.toml` は通常ファイル（symlink 不可・O_NOFOLLOW|O_NONBLOCK で開き fstat で確認）で
  64 KiB 以下でなければならず、超過・非通常ファイルは判定不能として拒否する（fde-t23 R3）。
- **人間専用の上書きは `<pw_dir>/.fde/push-human.toml`**（fde-t23 R2）。人間が自分で作る（例: `printf 'push = "human"\n' > ~/.fde/push-human.toml`）。
  `push = "human"` があれば、push.toml がどうであれ委任 push-grant は exit 1。無ければ上書きなし。読めない・壊れている・
  通常ファイルでない・64 KiB 超は判定不能で拒否。gate は `push-human.toml`・`push-grants`・state dir へのモデルの書き込みを拒否し、
  `<pw_dir>/.fde/push.toml` ちょうど 1 ファイルだけを例外として許可する（symlink 先・hardlink（link 数が 1 でない）・
  `..`・cwd 相対・`.fde` 自体が symlink・保護パスを source にする `ln`/`mv`/`cp`・1 コマンドで保護パスにも書くものは拒否）。さらに push.toml の**内容の読み書きだけ**が例外で、push.toml を
  ディレクトリとして使う語（`push.toml/x`・`push.toml/../x`・`push.toml/./x`・`push.toml/`。絶対・`~` の両綴り）と、push.toml ちょうどの語と同じコマンドにある
  `ln`/`mkdir`/`mv`/`cp`/`rm` 等の entry 操作は拒否する（backlog 0368414e）。
  ホームが判定不能なときも拒否する。この上書きは verdict の author≠verifier と git の事実の判定とは別軸で、それらは変わらない。
- grant を書く前に、`overwatch record-finding` で review entry を記録し、その stdout の JSON が `recorded == true` でなければ
  exit 2 で grant を書かない。人間の AskUserQuestion の経路には review entry は要らない。
- grant 本体は人間発行と同じ束縛（`<pw_dir>/.fde/push-grants/<sha>-<sha256(ref)>.json`、有効期限 3600 秒）で、
  追加項目 `issued_by = "delegated"`・`verifier`・`author`・`verdict_sha256` を持つ。`.githooks/check-push-grant.py` と
  `fde git-credential` は論理変更なしでこれを受け付ける。
- モデルが呼んでよい形は `fde push-grant --delegated --verdict PATH URL REF SHA` の 1 形だけで、それ以外の `fde push-grant` 呼び出しは gate が拒否する。
  gate が検出できるのは「`fde` の直後にサブコマンド語が独立した語として続く形」だけで、その形に env prefix（`FDE_STATE_DIR=...` / `PATH=...` / `env ...`）・wrapper・連結（`;` `&&` `|`）・redirect・引用が付いたものは拒否する（target 登録の有無に依らない）。
  それ以外の起動形（`FDE_STATE_DIR=... python3 -c "...subprocess.run(['fde','push-grant',...])"`・binary のコピー改名・`exec -a fde` など）は text gate では閉じられない。
  これは binary 自身が拒否して閉じる（R13。test-grant-dir を含まないビルドのみ。verdict を読む前に検査し、拒否はすべて exit 2・grant なし・stderr にトークン `push-grant-env: <種別>`）:
  (a) `state-dir`: 解決された state dir が `<pw_dir>/.fde`（pw_dir は getpwuid、HOME ではない）と正規化後に等しくなければ拒否（`FDE_STATE_DIR`・`HOME`・`HARNESS_SANDBOX_HOME` を含む）。
  (b) `GIT_`: `GIT_DIR`・`GIT_WORK_TREE`・`GIT_COMMON_DIR`・`GIT_INDEX_FILE`・`GIT_OBJECT_DIRECTORY`・`GIT_ALTERNATE_OBJECT_DIRECTORIES`・`GIT_NAMESPACE`・`GIT_CEILING_DIRECTORIES`・`GIT_DISCOVERY_ACROSS_FILESYSTEM`・`GIT_EXEC_PATH`、または名前が `GIT_CONFIG` で始まる変数が設定されていれば拒否（`GIT_EDITOR` 等は拒否しない）。名前が UTF-8 として復号できず `GIT_` で始まる変数も拒否する。
  (c) `repo-remote`: cwd のリポジトリに、URL が引数の URL と完全一致する remote が無ければ拒否（trusted git をクリア済み環境で実行して読む。grant を 1 つの clone に束縛するものではない）。
  (d) `git`: git は PATH で解決しない。固定リスト `/Library/Developer/CommandLineTools/usr/bin/git`・`/Applications/Xcode.app/Contents/Developer/usr/bin/git`・`/usr/bin/git`（Linux のみ）の順に、存在し root 所有で group/world 書き込み不可の最初のものを絶対パスで実行する。無ければ拒否。PATH 先頭の偽 git は実行も拒否もされない。verdict を読んだ後の git（R2 の fast-forward・target の common dir・target 解決・report・review entry 記録）もすべて、同じ trusted git を `env_clear` + 下記の環境で実行する（git spawner を引数で渡す。大域状態は使わない）。
  (e) `overwatch`: `<pw_dir>/.claude/plugins/installed_plugins.json` の単一の `overwatch@<marketplace>` エントリ（install record も 1 件）の `<installPath>/bin/overwatch` を実行する（review entry 記録時。PATH・cache 走査は使わない。`env_clear` + 下記の環境で実行する）。ファイルが無い・parse 不能・複数なら `overwatch` を名指しして exit 2。
  git と overwatch の子プロセスの環境は `PATH=/usr/bin:/bin`・`HOME=<pw_dir>`・`LANG=C`・`GIT_CONFIG_NOSYSTEM=1`・`GIT_CONFIG_GLOBAL=/dev/null`・`GIT_NO_REPLACE_OBJECTS=1` のみ。アカウントの home が決定できないときは `HOME=""` にせず exit 2・grant なし。test-grant-dir ビルドは R5 の継ぎ目（PATH 上の偽 overwatch・一時 base dir）のまま変わらない。
  さらに、fde を起動する Bash コマンドは、サブコマンド語を静的に literal へ解決できないとき（`$v`・`$(...)`・バッククォート・glob・閉じない引用符）、
  動詞を問わず拒否される（`v=push-grant; fde $v ...` や `fde $(echo push-grant) ...` が隠れ蓑にならない）。解決できない = 判定不能 = 制限側。
- `fde push-grant --delegated` は、cwd のリポジトリから target を解決できないとき（git の top-level を判定できない等）は exit 2 で grant を書かない
  （「記録する対象なし」ではなく判定不能として扱う）。
  `<pw_dir>/.fde/push-grants` と `push.toml` はモデルが書けない（gate が、`FDE_STATE_DIR` が別の場所を指していても守る）。
- `--delegated` を付けない `fde push-grant` は exit 1 になる。

**限界（self-declared・未強制）**: fde が確認するのは verdict の形だけで、検証者が別の agent として実際に走ったことは観測できない。
`author` / `verifier` の別個性は文字列として **self-declared** であり、強制されない。この一文は review entry にも載る。
人間は review entry を事後にレビューし、意見は `interventions record --kind O --note X [--ref ID]` の O レコードに残す。
O レコードを後続の判断に結びつける配線は、この増分では行わない。

人間に見える文面は `scripts/push-grant-question.py` が作るが、モデルがそれを改変せずに貼る保証は無い。発行側が検証するのは印だけである
（残余。文面を発行側が再導出して不一致を拒否する設計は次以降の増分）。

## 3. 実際の保証（限定付き）

grant の置き場は `<pw_dir>/.fde/push-grants`。`pw_dir` は `getpwuid` が返すアカウントのホームであり、`$HOME` 環境変数ではない。

fde の gate の `state_dir_guard`（`gate.rs:1572`）は、この directory をモデルに対して Write/Edit では拒否し、
Bash でもそれを名指しするコマンドは拒否する。**ただしこれは、gate 自身の state dir
（`$HOME`・`FDE_STATE_DIR`・`HARNESS_SANDBOX_HOME` から解決される）が同じ `<pw_dir>/.fde` に解決される間だけ**成立する。
state dir が別の場所に解決されるなら、grant directory は guard の対象外である。
さらにこれは fde plugin の gate が有効で、gate が解決できる範囲に限る。

したがって保証は「gate が有効で state dir が `<pw_dir>/.fde` に一致する限り、モデルは通常の経路では grant を書けない」までであり、
それ以上ではない。

## 3b. credential helper（`fde git-credential`）— 見えるものと見えないもの

git の credential helper は protocol・host・path（`useHttpPath=true` のとき）しか受け取らず、push する refs も sha も **never the refs**
（見えない）。したがって helper は「この remote URL に対する valid unexpired な main grant があるか」だけで判定し、ref や sha では判定しない。

- 保証: grant が無い（または期限切れ）なら helper は資格情報を渡さない。偶発的な `git push --no-verify` は認証で止まる。
- **A20 の窓**: helper を入れても、grant の 60 minutes の間は、別の main sha の `--no-verify` push や別の branch の push が資格情報を得る。
  sha を束縛するのは hook だけである。
- **A20 の窓は、委任発行（§2b）で widen する**: 委任 grant が定常的に発行されると、60 minutes の間に別の main sha や別 branch の push が
  資格情報を得る状態（helper は ref を見ない）が、人間が都度答える場合より頻繁に開く。review entry にはこの
  widened-window の注記（`routine delegated grants widen the A20 window`）が載る。窓は塞がれていない。
- helper は既存の下流 helper（osxkeychain）を包み、自前の secret store を持たない。protocol 上 `operation` is the final argument であり、
  `path` is stripped before the downstream helper に渡す。gate は URL 単位（`credential.<url>.helper` と `useHttpPath=true`）で、他 repo の push には触れない。
- **設定は repository 単位の repo-local config に入る**（旧版の「人間の global `~/.gitconfig`（A21）」は撤回。
  ユーザー裁定 2026-12-13 (2)「すくなくともrepogitoryごとにして」、backlog b8735dfd）。`scripts/push-credential-install.py --print [--repo DIR]` は
  `git -C <repo> config --local credential.<url>.useHttpPath true` / `--add credential.<url>.helper ""` /
  `--add credential.<url>.helper "!<resolver> -- osxkeychain"` を出力する（`--global` は使わない。repo は `--repo`、無ければ cwd の git top-level。
  top-level が決まらなければ global へは fallback せず `Undetermined` で exit 1）。URL が `.git` で終わるときは `.git` 無しの綴りにも同じブロックを出す。
  コードは git config に書かない（スクリプトは出力するだけで、人間が `!` で実行する）。
- **version-independent**（ユーザー裁定 2026-12-13 (1)「plugin version の bump のたびに再実行が要ってはならない」）: インストールは一度だけで、
  `scripts/fde-credential` を `~/.local/share/fde/fde-credential` へ `install -m 755` する（`mkdir -p` と一緒に出力される）。helper 値はこの
  固定 path を指す。resolver は実行時に `<アカウント home>/.claude/plugins/installed_plugins.json` から現在の fde@yukineko の installPath を引き、
  `<installPath>/bin/fde git-credential "$@"` を exec する。したがって **fde の version bump・autoUpdate・rollout GC のたびの re-install は要らない**
  （旧版の「cache-bin の path が version ごとに変わるので毎回 re-run」は撤回）。resolver を更新したいとき（`scripts/fde-credential` 自体を変えたとき）だけ
  `install` を含む出力済みコマンドを再実行する（re-run the printed commands。version bump のたびではない）。実行するまで helper は inert で、`--no-verify` は開いたままである。
- resolver は fail-closed: home は `$HOME` ではなくアカウント DB の pw_dir（`$HOME` は呼び出し側が制御できる）。installPath は絶対 path で、その
  realpath が `<pw_dir>/.claude/plugins/cache/yukineko/fde/` 配下でなければならず、`bin/fde` の realpath も同じ配下で実行可能でなければならない。
  user-scope の install がちょうど 1 つに解決できなければ、stdout には何も出さず（git は「資格情報なし」と読む）、理由を stderr に出して exit 1 する。
- `--check [--remote-url URL] [--repo DIR]` は git の credential.c と同じ順序で有効な helper list を計算し（system, global, local, worktree, command line。
  空値は list をクリアする）、**有効な helper が repo-local config 由来であること**を要求する。global 等から来ていれば exit 1（`not the repo-local`）。
  最終 list が自分の helper だけで `useHttpPath` が true のときだけ exit 0。判定不能（git 失敗・パース不能・`*` `@` `%` を含む URL セクション・
  `target/` 配下の path・`FDE_TEST_GRANT_HOME` を含む build など）は exit 1。旧形式（version 固定の `fde git-credential`）も `--check` は受理する。
  他 worktree の worktree-scoped config は見ない（documented gap）。
- launcher は、`quit=1` が無い（without quit=1）と exits 2 する。fail-closed で、判定不能は資格情報を渡さない。

### 3b-1. 保証の勘定（repo-local config への移行で、何が弱くなったか）

旧版は「repo / worktree 側の config は helper を外せるので §4 の config override と同じ class で、**保証に数えない**」とし、
helper を人間の global config に置いていた。**今は helper が repo-local config にしか無い**。これは**より弱い根拠**であり、
ユーザー裁定 2026-12-13 (2) で受け入れた（弱くなったことを隠さない）。

- 保証が**残る**もの:
  - resolver は fail-closed（上記）。解決できなければ資格情報は渡らない。
  - push には依然として push grant が要り、`.githooks/check-push-grant.py` が pre-push で検査する（§2・§3）。helper は hook の代替ではなく補助。
  - blastguard は、モデルが repo の git config を **ファイル書き込みで**書き換える経路を止める（コード読みによる。blastguard を実行して観測したものではない）:
    Write tool の `.git/config` は `exclude::is_git_internal` により flat Deny（`crates/blastguard/src/detect/file_tool_call.rs` `detect_write`）。
    shell からの書き込みは `crates/blastguard/src/exclude.rs` の protected path（`**/.git/config`・`config.worktree`・`worktrees/*/config`）と
    `crates/blastguard/src/detect/ast/judge/deny_targets.rs` の entry（`**/.git/config`、`lift_in_checkout: false`）に当たる。
- 保証が**無い・確認できていない**もの:
  - **止まらないと観測済み（値付きの set）**: 旧版はここで「`git config <key> <value>` / `git -c` による command-valued key
    （`credential.helper` を含む）の設定は known-safe 値以外なら exec-ban で拒否される」と書いていたが、**誤り**だった（コード読みだけで、観測していなかった）。
    2026-12-19 に blastguard 0.2.1694 を実行して観測したところ、`git config credential.helper '!evil'`・`git config --global credential.helper '!evil'`・
    `git -c credential.helper='!evil' push`・`git config credential.helper foo`・`git config --replace-all credential.https://github.com.helper foo` は
    すべて **allow**。対照の `git config alias.x '!touch /tmp/zz'` も allow で、2026-12-08 の mission 裁定（KEEP に残る rule だけが判定する）と整合する。
    **repo-local の set は閉じた**（ユーザー裁定 2026-12-19「repo-local の set を全部止める」、backlog `cd8e9b98`、blastguard 0.2.1697）:
    `--global` / `--system` の付かない `git config` による `credential.*helper` の書き込みは、値に関わらず `git-credential-config-deny` が拒否する
    （exec-ban に当たる値でも、credential rule が先に判定する）。`backlog_20261219_credential_helper_set_local.rs` は 12 passed（2026-12-19 観測）。
    `git -c credential[.<url>].helper=<任意の値>`（その 1 回の git 呼び出しだけ helper を差し替える）も、ユーザー裁定 2026-12-19「止める」
    （backlog `564ec877`、blastguard 0.2.1700）で値・subcommand に関わらず拒否する。`backlog_20261219_git_c_credential_helper.rs` は 9 passed（2026-12-19 観測）。
    **残る穴**: `git config --global credential.helper '!evil'`（global の set は 2026-11-07 の known-safe 裁定の側。mission filter で allow）、
    および `--config-env`・`GIT_CONFIG_*` 環境変数による注入（未テスト）。これらは保証に数えない。
  - **閉じた穴（backlog `72e50cf1` → `39e48b05`、`bf9741d0`、`ebb70da7`）**: `git config --local --unset(-all) credential.<url>.helper`・
    `--remove-section credential.<url>`・セクション名だけの `--remove-section credential`・`--edit`・`--replace-all` での空値の設定、
    および git が受け付ける長オプションの省略形（`--unset-a`・`--remove-sec` など）は、`crates/blastguard/src/detect/git/credential_config.rs`
    （rule `git-credential-config-deny`）が拒否する。`git_config_credential_unset_20261213.rs` は 14 passed、
    `backlog_20261219_credential_config_fixed.rs` は 5 passed（2026-12-19 観測）。`backlog_20261219_credential_config_holes.rs` の
    ignore 付き RED 4 本のうち直った 3 本は ignore のまま残る（その macro 呼び出しの編集を test-weakening gate が判定できないため）。
  - **UNVERIFIED**: fde gate が repo の git config 書き込みを拒否するか。fde gate は登録された target の変更を見る仕組みで、この repo の
    `.git/config` を守る rule を読んで確認していない。保証に数えない。
  - 別 repo の clone・別 worktree 共通の config（`git config --local` は common dir の config に入るため worktree 間で共有されるが、
    別 clone には効かない）。helper を入れていない clone は `--no-verify` が開いたまま。
  - §4 の A25（config override）と A22（gh の token）は、これまでどおり穴のまま。repo の `.git/config` reset（repo 内の `[credential] helper =`）は
    A25 に既に挙がっており、今回の移行で**helper の唯一の置き場がその経路の標的になった**。
  - §0 のとおり守備範囲は事故の防止と記録まで。「偽造できない」とは主張しない。

## 4. 既知の穴（観測した事実。ここでは塞がない）

- `git push --no-verify`。blastguard にこれを止める rule は無い（`git_stage.rs:535` は flag 表の項目）。
  user 裁定 2026-12-12「穴として記録し次で塞ぐ」により、helper（§3b）で偶発的な経路を塞いだ。helper を入れるまでは開いている。
- `fde ask-record` を別名で起動する、または変数・コマンド置換・glob 経由で起動して gate が解決できない場合（`ask.rs:25-27` が認めている）。
- 実モデル呼び出しの証跡に対する forged transcript（transcript の偽造）。
- Write tool で作ったスクリプトを python で実行し、push-grants に書き込む。gate が見るのはスクリプトのパスで、書き込み先ではない。
- `core.hooksPath` を設定していない clone（hook は opt-in で、無ければ存在しない）。
- `gh api` と token の穴（A22。記録のみで塞がない）: gh 自身の keyring token（`gh auth status` は keyring と答える。2026-12-12 観測）を
  `gh auth token` や `gh api` が credential helper 無しで使う。git の pre-push も helper も通らない。
  保存済み token の直接読み取り（`git credential-osxkeychain get`、`security find-generic-password`。`security` は 2026-12-06 の
  misc-Allow ruling により system rule で Allow のまま）の後に `git push https://x:<token>@github.com/...` を実行する経路もある。
  塞ぐには token をエージェントの届かない所へ移す人間のマシンレベルの変更が要り、本増分では行わない。
- config override による helper の迂回（A25。A22 と同じ class で、記録のみ）: `git -c credential.helper= -c credential.helper=osxkeychain push ...`、
  `GIT_CONFIG_GLOBAL`、`GIT_CONFIG_COUNT`（`GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n`）、`GIT_CONFIG_PARAMETERS`、
  helper を持たない config を指す `HOME` override、repo の `.git/config` reset（repo 内の `[credential] helper =`）。
  URL の別綴り（大文字小文字違いなど。`.git` 無しの綴りは `--print` が同じブロックを出す）も URL-scoped helper の外で、同じ A25 class。
  the same OS user can reconfigure or read its own credentials: エージェントは同じ OS user で動くので、自分の資格情報を設定し直すことも読むこともできる
  （PLAN:74 が既に述べている限界）。helper が塞ぐのは偶発的な `--no-verify` の経路であって、本気のモデルではない。
- main checkout の `.githooks/` の編集（再観測した。下に引用する）。
- 上記以外の environment-variable 経由の経路（モデルが制御する変数が、本書が固定していない経路で git や python に届く場合など）。
  これは列挙するだけで追跡しない。守備範囲が §0 だからである。

### `.githooks` の Ask / Deny（本書執筆時に再観測した）

- Write/Edit: `crates/blastguard/rules/protected.toml` に
  `id = "protected-path"` / `decision = "ask"` / `"protected.classes" = ["protected_path"]` の rule がある。
  `.githooks` は `crates/blastguard/src/exclude.rs` の protected-path 一覧（`.githooks`、`.githooks/**` 等）にあり、
  `detect/protected_call.rs` が `exclude::is_protected_path` で判定して class `protected_path` を立てる。結果は **Ask**。
- Bash の `cp` / `mv`: `crates/blastguard/rules/protected_write.toml` は `main_only_dirs = [".githooks"]`
  （main checkout の `.githooks` だけ。linked worktree の同名 directory は checkout 自身の tracked file として対象外）を持ち、
  `cp` は `kind = "dest"` の writer である。`src/protected_write.rs` の先頭 doc は「protected path への書き込みは Deny」と述べる。結果は **Deny**。
- 食い違い: 本書は rule とコードを読んだ観測であり、blastguard を実行して Ask / Deny を確かめたものではない。
  linked worktree 内の `.githooks` は Bash の Deny 対象外である。

## 5. 次の増分

credential helper は §3b で入った（人間が `!` で入れるまで inert）。残りは資格情報の除去（A22 の人間のマシン変更）。blastguard に rule は足さない（凍結）。

## 6. F9 の観測: up-to-date な push でも pre-push は空の stdin で走る

git は up-to-date な push でも pre-push を起動し、stdin は空になる。実測の fixture `scripts/fixtures/prepush_uptodate_stdin.txt` の逐語:

```
ARGS: origin <remote-url>
--- STDIN ---
--- END ---
```

引数（remote 名と URL）は渡るが ref 行は 0 行。checker は判定不能として block する
（"no ref lines on stdin: nothing to authorize, or a manual run"）。何も push されない no-op push も block される（既知の nuisance）。

## 7. F6 運用規則（OPERATING RULE。コードは強制しない）

これは operating rule であり、コードが強制するのは hook による grant の検査だけである。

- main の push は、60 minutes 有効の grant を要する。grant は、人間の回答（AskUserQuestion）か、委任発行（§2b。
  人間が push.toml に `remotes = [...]` を一度書いたあと、AI が `fde push-grant --delegated` で発行し、人間は事後にレビューする）で得る。
  **push with a grant** が規則になる。push.toml が無い間、委任 push は拒否され、人間の経路だけが残る。
  これは `push as you go` の ruling と batch-integration / owner-push の ruling を「grant 付きで push」に変更する。
- 無人の /flow が該当の push に達したら、push をやめる。pending push（ref と sha）を報告に記録し、他の作業を続ける。
  hook を回避して再試行しない（`--no-verify` も別構文も使わない）。flow 側の要件は後で backlog に起票する。
- bootstrap: この変更自体の統合 push にも grant が要る。
