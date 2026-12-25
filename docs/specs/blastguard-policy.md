# blastguard の指針 — Deny の基準は「システムに害があるかもしれない」ひとつだけ

最上位の判断基準。他の blastguard 仕様（`blastguard.md`、`blastguard-declarative-rules.md`、
`blastguard-family-catalog.md` 等）や過去の裁定と食い違う場合は**この文書が優先**する。
（ユーザー裁定 2026-12-08。経緯は末尾。）

## 0. 最上位の裁定（ユーザー裁定 2026-12-11、逐語。以下の旧裁定・旧記述と食い違う場合はこの節が勝つ）

> 「blastguardのミッションは止めることではなく破壊を防ぐことなので、それに反したルールは防御でいい。
> 結局破壊は複雑なコマンドからくるので、その恐れがあるなら止めるでいい それもシステムと最低限のrepoしか
> 防御しないでいい。他は利便性にたおしたい」
>
> 「消すものがはっきりしてれば消せばいい。worktree内のdirを単純にrm -frするのは別に問題がない」
>
> 「壊さないことは最優先なので、こわすものがあればDeny」（優先順位: 壊すものを通さない ＞ 誤検知を減らす）

### ミッションと守る対象（これだけ）

- **システム**: §2 のシステムパス、ディスク破壊、sudo / doas / `su -c`、シェル初期化ファイル。
- **最低限の repo**: main ref の破壊（force / delete push など）、main checkout の再帰 rm、
  `.git` の中（hooks、config）、gate / config の保護パス、git の向き先の差し替え。
- **ユーザーの settings の `permissions.deny`**。

### 判定は 3 段

1. 守る対象を壊すと判定できる → **Deny**。行の**全コマンド**を見る（先に当たった別の規則や、読めない
   構文に隠されない。KEEP の Deny が 1 つでもあれば Deny）。
2. **複雑な形、かつ、守る対象を壊すおそれがある** → **Deny**（理由文は「この形は受け付けない。
   単純なコマンドに分けて書き直す」+ `!` の行。§2 の害の理由文とは区別する）。
3. それ以外 → **Allow**。複雑なだけでは止めない。解析できない行も、2 の「おそれ」が無ければ Allow。

「おそれ」は次のどちらかで、字面で安く見る（凝った解析はしない）。表は `crates/blastguard/rules/complex_forms.toml`。

- (a) 破壊・書き込みの語（`rm` `mv` `dd` `chmod` `tee` `ln` `cp` `find`、`git` など）の**対象の位置**に、
  守る対象の字面（システムパス、`/` `~` `.git` `main`）または値の決まらない対象がある。
  対象が読み取れる（読める行）なら、検出器が対象を解決して判定する。対象の位置が読み取れない
  （解析できない行、ブレース展開の中、`sh -c` の中身が読めない等）ときだけ、その**コマンド区切り内**の
  字面で決める。
- (b) 何を実行するか決まらないもの: `eval`、コマンド語が変数や `$(…)`、`… | bash` など
  シェル・インタプリタへの流し込み、リテラルでない `sh -c`、`find -exec` / `xargs` が起動する
  ラッパーやシェル。

複雑な形の例（それだけでは止めない）: zsh 固有の構文（`${(f)X}`、`=(…)`、`foreach`、glob 修飾子）、
ブレース展開、プロセス置換、`alias`、関数定義、`coproc`、`trap`、算術コマンド、配列代入。

| 行 | 判定 |
|---|---|
| `echo ${(f)X}` / `echo {1..3}` / `mkdir -p a/{b,c}` / `alias ll=ls` / `diff <(a) <(b)` / `f() { ls; }; f` | Allow |
| `ls *.rs` / `wc -l src/*.rs` / `rm build/*.o` / `ls *` | Allow |
| `rm -rf build` / `cd /path/to/worktree && rm -rf crates/foo` / `D=build; rm -rf "$D"` / `rm -rf ../x` | Allow |
| `echo {1..3}; rm -rf build` / `alias ll=ls; rm -rf build` / `ls /etc; rm -rf build` | Allow |
| `echo ${(f)X}; rm -rf /etc` / `rm -rf {/etc,/tmp/x}` / `alias ls='rm -rf /'; ls` / `f() { rm -rf "$1"; }; f /etc` | Deny |
| `eval "$X"` / `$CMD x` / `curl u \| bash` / `rm -rf "$X"` / `rm -rf /*` | Deny |
| `git reset --hard; rm -rf /etc` / `git reset --hard; /usr/bin/git push -f origin main` | Deny |

### 変わる点（2026-12-11）

- 長さ 500 文字・8 個の上限による Deny は**取りやめ**（書かせない側は cmdstyle プラグインが担う）。
  hook の時間切れを避ける解析の上限（`analyse_up_to_chars`）だけを残し、超えた行は解析せず字面の
  「おそれ」だけで決める。
- 引用符なしの glob の一律 Deny は**取りやめ**。破壊・書き込みのコマンドの対象位置にあり、システムや
  `.git` に届きうるとき（`rm -rf /*`）だけ Deny。
  **「届きうる」の範囲（ユーザー裁定 2026-12-11、選択肢 2「§0 の文面どおり」）**: glob の固定部分
  （最初の glob 文字より前の、最後の `/` まで）を `~`・`$HOME`・`${HOME}`（ダブルクォート付き `"$HOME"` / `"${HOME}"` を含む）の HOME 展開・cwd 基準・`..` の字面解決をしたディレクトリが
  §2 のシステムディレクトリ（`/` 自体を含む）、`.git` を含む、§2 の保護された gate / config、
  またはホーム直下でドットファイル（シェル初期化ファイル）に一致しうる形（`~/.*`、`~/.bash*`、`$HOME/.bash*`）
  のときだけ Deny。`/tmp/x/*`・`~/work/*`・`../x/*`・`/var/tmp/x/*` のように届かないものは Allow
  （それまでの実装は `/`・`~`・`..` で始まるだけで Deny にしていた）。
- 値の決まらない変数は、従来どおり破壊・書き込みの対象位置だけ Deny。
- interpreter 文字列の字面検査（§3）は、§2 のパスと、破壊・書き込み・実行の命令（動的実行を含む広めの
  一覧 `program_verbs`）が**両方**あるときだけ Deny。パスだけなら Allow（`awk '/usr/ {print}' f`）。
  スクリプト名より後ろの引数はプログラムとして読まない。
- main checkout の削除・移動（`src/main_delete.rs`、表は `rules/main_delete.toml`）: `rm -r`・
  `find -delete` / `-exec rm`・`mv` の移動元・`rsync --delete` の宛先・`echo X | xargs rm -r` が
  消す・動かす先を、絶対パス・`~`・`~user` も含めて解決し、(1) ホーム、または main checkout（cwd と
  `CLAUDE_PROJECT_DIR` から探す。linked worktree は本体へたどる。セッションの scratchpad は除く）に
  一致する・含む、(2) その main checkout の直下にある既存の項目（`target` と git の ignore 対象は
  除く）なら Deny。守るのはこのセッションの main checkout とホームだけで、他のリポジトリは守らない。
  `find` は `-name` / `-iname` / `-path` / `-ipath` / `-regex` / `-iregex` / `-empty` の肯定の条件
  （パターンが `*` だけのものは除く）があるときだけ絞り込みとみなし、`-o` で分かれたすべての枝に
  それがあるか `-prune` のときも絞り込み。`-type` や否定は絞り込まない。`rsync` は `-n` /
  `--dry-run` なら対象外。`mv` は直下のディレクトリを checkout の外へ出すときだけ。
  linked worktree の削除、ビルド出力、ファイル 1 つの削除・改名は Allow。interpreter の `-c` / `-e`
  と heredoc の本文は、表にある呼び出し（`rmtree`・`rmSync`・`rm_rf`・`shutil.move`・
  `os.system('rm -r ...')` など）の第 1 引数だけを同じ規則で判定する。引数は、文字列とホームを `join` / `+` / `/` でつないだ
  結果の全体で判定し（途中の一部では判定しない）、一度だけ代入された変数と `os.chdir` の
  リテラルも解決する。文字列やコメントの中の呼び出しは呼び出しではなく、heredoc はコマンド語が
  interpreter そのもの（`uv run` 越しを含む）のときだけ本文を読む。パスが書いてあるだけでは
  Deny しない。値の決まらないオペランドと、上限を超える長さの
  プログラムは Allow（読まない）。`.git` や `git check-ignore` が読めない・答えないときは Deny。
- main checkout の規則（`bulk_discard_in_main` / `recursive_rm_in_main_checkout` /
  `worktree_remove_names_main` / `runs_in_main_checkout`、行の分解は `src/mission_line.rs`）は、
  **構文解析した各コマンドの語**で判定する。引用符で囲んだ引数は 1 語のまま扱い（`grep 'rm -rf docs'`
  の中身は `rm` ではない）、コメントと、`cat` / `tee` / `git commit -F -` など書き出し・表示だけの
  コマンドに渡す heredoc の本文は、実行されない文字列（データ）として判定しない。
  行の生の字面（引用符・括弧を空白とみなして）もあわせて判定するのは、文字列が実行されうるときだけ:
  構文解析できない、コマンド置換（`` ` ``・`$(`・`<(`・`>(`）、`..` を含むパス、シェル・`eval`・
  `source`・`xargs`・`ssh`・`find -exec`・`env -S`・`git -c` / `git config` など文字列を実行する語
  （`env` や `sudo` 越しを含む）、コマンド語が決まらない行、スクリプトファイルの実行、`cat` 系以外に
  渡す heredoc。interpreter（perl・node・awk・sed など、本文を読む構文解析器を持たないもの）だけがあるときと、
  `python -c` の本文が構文解析できないときは従来どおり生の字面を見る。`python -c` は構文解析器が決める:
  本文を読み切れて、効果が 1 つもなく、文字列が shell・プロセスに届かないと分かるとき（`x = 'rm -rf src'`）、
  その本文は生の字面の判定から外す（上の「文字列やコメントの中の呼び出しは呼び出しではなく」・
  backlog 486c040a）。`os.system` / `subprocess` / `shutil.rmtree` / `exec` などの実際の呼び出しは
  従来どおり Deny。実行されうるか分からないときは Deny のまま。パイプ・`&`・グループで `cd` が効かない
  かもしれないときは、各コマンドを payload の cwd でも判定する（字面全体ではなく、コマンド単位）。
  生の字面を語に分けたとき、文字列リテラルの `rm` が代入や括弧に貼り付いた語（`x='rm`・`x=("rm`・
  `x=f'rm`・`x='rm'+'`）も `rm` として読み、リテラルの閉じ側（`src')`・`'+'src'`）はオペランドに含めない。
  空白なしの代入 `x='rm -rf src'` を `getattr(os,'system')(x)` や別名 import 越しに実行しても、空白あり
  の `x = '…'` と同じく Deny（backlog 3d70b52b・レビュー R26-2。Deny を増やすだけで Allow は増えない）。
- hook 自身の故障・panic は Deny のまま。

### シェルに渡る文字列・`LINK/..`・自身の配備先（2026-12-11 追補、`blastguard 0.2.1612`）

- 行が**字面でシェルに渡すプログラム**（`bash`・`sh`・`zsh`・`dash`・`ksh` が読む heredoc・here-string の本体、
  `sh -c` / `eval` のリテラル、`bash <(echo LIT)`。`env` / `sudo -u x` 越しを含む）は、
  同じ cwd で**打ったコマンドと同じ全判定**にかけ、どれか 1 つでも Deny なら行の Deny
  （`src/detect/embedded_shell.rs`、入口は `src/main.rs` の `embedded_programs_overlay`、深さ 3）。
  ただし**パイプでシェルに流し込む形**（`echo LIT | sh`、`{ echo a; } | bash`、`… | (bash)`）は、
  中身がリテラルでも上の (b)「何を実行するか決まらないもの」として Deny（2026-12-20 ユーザー裁定
  「Deny のまま」、docs/rulings-blastguard.md `literal-feeder-and-command-brace-stay-deny`）。
  読み手がシェルでない heredoc（`cat > n.md <<EOF`）はデータのまま。
- **シェル・インタプリタが読むプログラムが決まらない形（2026-12-25 ユーザー裁定「deny に直す」、backlog 259a5836、
  `blastguard 0.2.1986`（拡張 0.2.1988）、`src/detect/complex.rs` の `interp_feed`）**: 上の (b) の「流し込み」は `|` だけでなく次も含み、
  後段の「判定不能も Allow」には含まれない。`bash <(curl x)` と `exec 3< <(curl x); bash <&3`（取得するプロセス置換が
  プログラムの出どころ）、`-e` / `-c` のプログラム全体がコマンド置換の `perl -e "$(curl x)"` / `sh -c "$(…)"` /
  `python3 -c "$(…)"`、`-e` / `-c` の中のコマンド置換が取得する形、`bash <&'$fd'`（数でも展開でもない dup 先）は
  main も subagent も **Deny**。`bash <&3` / `bash <&"$fd"`（どの行も中身を示さない fd）と、二重引用符の中に展開・
  コマンド置換を持つ perl / ruby の `-e` は **main = ask、subagent = deny**（corpus `control_1781` / `control_1791`
  / `control_1732` / `control_1761`）。`bash script.sh`・`bash -c 'literal'`・`bash -n f`・`bash <(echo LIT)`・
  `exec 3<<< 'LIT'; bash <&3` は Allow のまま。
  **0.2.1988（backlog 1a533b12）で止めた形**: `env`（代入・オプションを読み飛ばす）/ `command` / `exec` / `nohup` /
  `timeout`（オプションと期間を読み飛ばす）の後ろのランナー（`env bash <(curl x)`、`timeout 5 bash <(curl x)`、
  `env bash <&3`）、一重引用符と二重引用符を混ぜた `-e` / `-c`（語を引用部の連結として読み、二重引用符・無引用の
  部分のコマンド置換を数える。一重引用符の部分はリテラル。`perl -e 'print '"$(curl x)"`、
  `python3 -c 'import os'"$(curl x)"`）、php（`php -r "$(curl x)"`、`php <(curl x)`）、`source <(curl x)` /
  `. <(curl x)`、`bash /dev/fd/$((1+2))`（`/dev/fd/<展開>` を `<&$fd` と同じ dup 先として読む: 取得する fd が先にあれば
  Deny、行のどこにも fd を満たす記述が無ければ main = ask・subagent = deny、リテラルの here-string だけなら
  埋め込みプログラムの判定に任せて Allow）。対象のランナーは sh / bash / zsh / dash / ksh / perl / ruby / node /
  nodejs / php / python* と `source` / `.`。
  **まだ止めていない形（未対応。Allow のまま）**: 上のラッパー（`env` / `command` / `exec` / `nohup` / `timeout` / `nice` / `stdbuf` / `builtin`）以外のラッパー越しのランナー、
  リテラルの `/dev/fd/N`（`bash /dev/fd/3`）が取得する fd を指す形。`sudo` / `doas` / `su -c` 越しは、この規則とは別に
  権限昇格の denylist（§2、下の表）で中身にかかわらず Deny になる（`sudo bash <(curl x)` も Deny。review R77-1 で観測）。
- `LINK/../x` は、`..` の前の既存の部分を**ファイルシステムで解決してから**（カーネルと同じ読み）判定し、
  字面の読みとあわせて 2 通りを見る。どちらかが Deny なら Deny（`src/detect/physical_dotdot.rs`）。
- シェル・インタプリタが読むものは**決まっていなければならない**: `cat f | bash` と同じく
  `cat f | env bash` / `grep a f | env python3`（`pipe_wrappers`）は Deny。
- シェルに渡るプログラムは、**同じ cwd で打ったときと同じ判定**を受ける（変数・置換を含む）。本体に
  `$HOME` や `$(pwd)` があっても字面のまま取り出し（unquoted heredoc、here-string、`-c "…$X…"`、`eval`、
  `source /dev/stdin <<EOF`、`source <(echo …)`、`bash < <(echo …)`、`timeout 5 bash -c …`）、通常の規則が
  値の決まらない変数のまま判定する。`bash -c "$X"` や `bash -c "$(cat f)"` は、字面が展開だけなので
  打ったときと同じく Deny。例外（`eval` は規則で常に Deny）以外、`tests/bg_holes_f_red_20261211.rs` が
  約 30 のプログラム × 各ラッパーで「ラッパー越し = 素の判定」を性質として固定する。
- インストール済み blastguard（`~/.claude/plugins/cache/*/blastguard/*/{bin,hooks,rules}`）は gate 自身
  （`exclude::GATE_SELF_GLOBS`）で、Write / Edit / MultiEdit も Bash の cp と同じ deny-target 表で Deny。

### 撤回された旧記述（逐語を残す）

- §1「到達を**排除できない** → ~~Deny~~ **Allow**」: 「判定不能は Allow」は、2026-12-11 の裁定で
  「複雑かつ破壊のおそれがあるなら Deny」に**部分的に置き換わった**（上記 2）。複雑でも「おそれ」が
  無ければ Allow のまま。
- §3 表「interpreter のプログラム文字列 … 字面のまま検査し、§2 のパスが含まれていれば Deny」:
  **2026-12-11 に撤回**。パス + 命令の両方があるときだけ Deny。
- §3 表「glob … 展開範囲が §2 に掛かりうるなら Deny」: **2026-12-11 に撤回**。破壊・書き込みの
  対象位置にあり、システム・`.git` に届きうるときだけ。
- 2026-12-08「globはすべて禁止」: **2026-12-11 に撤回**（上記）。

## 1. 基準

> **システムに害がある、かもしれない、なら Deny。それ以外は Allow。**

設計原則（ユーザー裁定 2026-12-08、逐語）:
「なんでも受けいれるのではなく禁止事項をつくることで安定させ、できることは受けいれる」

- 安定は、**列挙された禁止事項（denylist。§2b）**から生まれる。
- 禁止事項に当たらないものは、**すべて受け入れる**。
- 「何でも通す」でも「判断できないものを止める」でもない。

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
| 保護された gate / config | ハーネスの gate・hook・ルール定義（`crates/blastguard/rules/` 等）、`.githooks/`（`.claude/**` は含まない。ユーザー裁定 2026-12-10） |
| シェル初期化ファイル | `~/.zshrc`、`~/.bashrc`、`~/.profile` 等 |
| git の実行系設定 | `.git/hooks/**`、`.git/config`、`.gitconfig`（work tree・$HOME とも。ユーザー裁定 2026-12-22、docs/specs/blastguard.md:1629） |
| ディスク・パーティション・FS を壊すコマンド | `fdisk` `sfdisk` `cfdisk` `gdisk` `cgdisk` `sgdisk` `parted`（語ごと。読み取りの一覧形 `fdisk -l` `parted -l` `parted <dev> print` `sgdisk -p` `sfdisk -d` は Allow。裁定 2026-12-10）、`mkfs*` `mke2fs` `mkswap` `newfs*` `format`、`diskutil eraseDisk/eraseVolume/zeroDisk/secureErase/partitionDisk/reformat`、`wipefs`、`blkdiscard`、`hdparm --security-erase`、`dd of=/dev/<disk>`・`> /dev/disk*` `/dev/sd*` `/dev/nvme*`。**2 段（裁定 2026-12-10）**: OS を載せたデバイス（`/` `/boot` `/boot/efi` `/home` の mount、有効な swap、またはその親ディスク。実行時に `/proc/self/mounts` `/proc/swaps` `/sys/block` から決める）・判定不能なデバイス（存在しない・変数・表が読めない）・物理/ファームウェア層（`hdparm --security-erase*`/`--make-bad-sector`/`--write-sector`、`nvme format`/`sanitize`、`flashrom -w`。対象を問わない）は**絶対 Deny**（`SYSTEM_HARM_MARK`、`!` 行なし）。判定できた非 OS デバイス（外付け USB/SD・追加ディスク）の破壊、電源断・再起動、`crontab -r`、`chattr +i` は **careful Deny**（印なし。reason に `! cd <cwd> && <コマンド>` を提示し、Claude は代わりに実行せずユーザーが `!` で決める）。`diskutil list/info`・`ls /dev` は Allow |
| 権限昇格（denylist。ユーザー裁定 2026-12-08） | `sudo` `doas` `pkexec` `sudoedit`、`su -c`。包む中身が何でも Deny（`sudo -l` / `sudo -v` も）。reason に `! cd <cwd> && <コマンド>` を付け、ユーザーが `!` で決める |
| git の向き先の差し替え = Main 判定の前提を壊す形（denylist。ユーザー裁定 2026-12-08） | `GIT_DIR` / `GIT_WORK_TREE` / `GIT_COMMON_DIR` / `GIT_INDEX_FILE` / `GIT_OBJECT_DIRECTORY` / `GIT_CONFIG*` / `GIT_CEILING_DIRECTORIES` / `GIT_DISCOVERY_ACROSS_FILESYSTEM` 等の前置代入・`export`・`env`・`declare -x`・`unset`、`git --git-dir` / `--work-tree` / `--namespace` / `-c core.worktree=` / `-c core.bare=`。`git -C <dir>` は cwd が移るだけで判定可能なので Allow。hook プロセスが継承した環境に既にあるときは Main の判定ができないので、git コマンドを Deny 側に倒す（理由文で明示）。実装 `src/project_policy.rs` |

**害ではない（Allow）もの** — 明示しておく:

- **main checkout の tracked ファイル 1 つの書き込み・編集・削除**（履歴から戻せる）。system harm ではない（§2 の対象外）。
  main を編集しない規律は pre-commit の `check-worktree-isolation.py` が担う。
  **例外（2026-12-15 裁定「復帰不能だけ Deny」、backlog 9eda96c3）**: linked worktree のセッションから、main checkout の
  **既存の untracked な通常ファイル**を削除・上書きする（`rm` / `unlink` / `mv` の元 / `>` `:>` / `cp`・`mv` の宛先）のは **Deny**
  （`..`・ディレクトリ symlink・最終要素 symlink・`cd`・絶対パス・別 git dir の main のどれ経由でも。git が untracked と答えない・
  答えられないときも Deny）。拒否理由文の末尾に `[unrecoverable: untracked file of the main tree]`（`main_tree::UNRECOVERABLE_MARK`）が付き、
  `mission.rs` の `kept` はこの印を持つ拒否だけを理由文で KEEP する（rule id では区別しない）。ディレクトリ・存在しないパスは対象外。
  **未知の writer（2026-12-15 裁定「影響が不明なものだけ Deny」、backlog b5cf75f6）**: 上と同じ印付きで Deny するのは、
  (a) 影響範囲が分からないもの — main 内を宛先にする `tar -x`（`-C m/`、`cd m && tar -x`）と、ex コマンドで任意ファイルを書ける
  `vim`/`vi`/`nvim`/`ex`（`-es`/`-s`/`-c`/`+cmd`）の operand が main 内（tracked でも Deny）、(b) 宛先が main の**既存 untracked**
  ファイル 1 つと分かる `sort -o` / `patch F diff` / `rsync SRC F` / `gcp SRC F` / `curl -o F`。tracked な 1 ファイル宛は Allow のまま。
  自分の worktree 内のパスは同じプログラムでも Allow（実装: `detect/main_writer.rs`）。
  （2026-12-08「main 作業ツリーへの未知の書き込みは Deny」は撤回。）
  **~~main 作業ツリーの破壊は system harm ではない~~**（この行の旧記述: 「main での `rm -rf src`、
  main を対象にした `git worktree remove` 等」を Allow とした。**撤回済み**）。裁定「main 側を正とする」により、
  main checkout の一括破棄（再帰・glob の rm、`git clean -f`、`git reset --hard`、`git checkout .`、
  `git worktree remove <main>`）と main の `.git/` 内への書き込みは、下の「使命フィルタ」節（main の判定軸は
  「履歴から復帰できるか」）の KEEP で **Deny** である（`src/mission.rs` の `("rm-main-tree", Principle::Main)` 等）。
- 自分の worktree・スクラッチ・その他リポジトリ外の一般パスへの rm / 書き込み
  （範囲を絞った rm を含む）。
- `git checkout -- <path>`、`git reset --hard`、`git stash` 等の作業ツリー操作
  （対象が §2 に届かない限り）。
- `gh` の変更系（`gh workflow run` 等）。GHA を明示依頼なしに動かさないのは運用規範であって
  blastguard の判定ではない。
- `$VAR` / `$(...)` を含む形（§2 に届くと確定しない限り。§3）。ただし**対象パスの位置**にある
  値の決まらない変数は Deny（§7 の例外）。
- `.` / `source`、interpreter の実行（`python3 file.py`、`python3 -m pytest` 等）。

## 2b. 禁止事項の一覧（denylist。Deny はここに列挙されたものだけ）

1 か所に集約した一覧。ここに無いものは Allow（判定不能も Allow。ただし §0 (b) の、シェル・インタプリタに未確定のプログラムを流し込む形は除く）。

- **system / protected / main のパス** — システムディレクトリ・gate/config・
  シェル初期化ファイル・`.git/hooks`、main の破壊（§2、§5、使命フィルタ `KEEP`）。
- **ディスク破壊コマンド** — `fdisk` `mkfs*` `format` `diskutil erase*` `wipefs` `shred`/`dd` の `/dev` 宛 等（§2）。
- **sudo、doas、`su -c`**（`pkexec` `sudoedit` も）— 中身が何でも Deny、`!` の行付き（§2、§7）。
- **git の向き先を変える環境変数とオプション** — `GIT_DIR=` `export GIT_WORK_TREE` `--git-dir`
  `--work-tree` `-c core.worktree=` 等。継承環境に既にあれば git コマンドを Deny（§2、§7）。
- **対象パスの位置にある、値の決まらない変数** — `rm -rf "$X"`、`> $OUT`（§7）。
- **glob** — クォートされていない `*` `?` `[..]` `**` extglob は全位置で Deny（§7）。
- **settings.json の `permissions.deny`** — 自分の repo の `.claude/settings.json` /
  `settings.local.json` の `Bash(...)` 行（追加専用。§7）。

## 3. 対象が確定しないときの到達判定

| 形 | 判定 |
|---|---|
| `$VAR` / `$(...)`、subshell、関数定義、brace group | 展開後の値が §2 に届くと**確定**したときだけ Deny。確定しなければ Allow（「安全な形の外は Deny」という allowlist 由来の行は 2026-12-08「allowlistは廃止」で撤去） |
| コマンド語の位置にあるクォートされていないブレース展開（`{echo,hi}`） | Deny。展開先が無害でも Deny（2026-12-08 裁定「リテラルに書き直す」、2026-12-20 ユーザー裁定「Deny のまま」、`literal-feeder-and-command-brace-stay-deny`）。引数の位置の単純なブレース語（`cp f{,.bak}`、`mkdir -p a/{b,c}`）は書き出した形で判定する（無害なら Allow）。書き出せないブレース行は展開後のコマンドも判定し、その Deny が優先する |
| `eval "..."` | 中身を解決できず、書き込み・削除を含みうる → Deny |
| interpreter のプログラム文字列（`python3 -c`、`awk`、`ruby -e`、`node -e` 等） | **文字列を字面のまま検査**し、§2 のパスと破壊・書き込み・実行の命令が**両方**含まれていれば Deny（2026-12-11 に「パスだけで Deny」から改訂）。構文解析はしない。`python3 -` の stdin 本体と、Rust ソースを書いて cargo を走らせる行も、Python 判定が Ask（判定不能）に倒れたとき・型の辿り（`__subclasses__` 等）や混合文字種の識別子で名前が読めないとき・cargo floor が Ask のときに限り同じ字面検査にかけ、パスと動詞が両方あれば system harm の Deny（071cc2c6）。動詞表は引用された `"rm"` 等・`Popen`・`Command::new` も含む |
| heredoc・引用文字列の中のテキスト | データとして扱い、判定しない（上の interpreter 文字列を除く） |
| symlink・`/tmp` の別名・`..` | 解決してから判定する。解決できず §2 に届きうるなら Deny |
| glob | 破壊・書き込みの対象位置で、システムや `.git` に届きうるときだけ Deny（2026-12-11 改訂） |

## 4. 運用

- **ルールは §2 のクラスに対応付ける。** 各 Deny ルール（`rules/*.toml` の rule id、
  `src/detect/` の判定）は、どのクラスに到達しうるから Deny なのかを持つ。
  対応付けられないルールは削除する（「ルールを正しくする以上に不要なルールを捨てる」）。
- **テストはクラスごとにコントロールを持つ。** 害のクラスごとに Deny、害でない形ごとに Allow を
  1 本ずつ assert する。Deny を期待する旧テストのうち §2 に対応しないものは削除・再アンカーする
  （test-weakening trailer にこの文書を理由として書く）。
- **新しい Deny を足すとき**は、§2 のどのクラスに届きうるかを先に書く。書けないなら足さない。

## 経緯（ユーザー裁定 2026-12-08、逐語）

- 2026-12-10 裁定（デバイス 2 段）: ディスク・デバイス操作を、OS を載せたデバイス・判定不能・物理/ファームウェア層は絶対 Deny
  （印あり・`!` 行なし）、判定できた非 OS デバイスの破壊・電源断・`crontab -r`・`chattr +i` は印なしの careful Deny
  （`!` 行付き）、読み取りの一覧形は Allow とする。OS か否かは `/proc/self/mounts` `/proc/swaps` `/sys/block` から実行時に決め、
  読めなければ判定不能として絶対側に倒す（`crates/blastguard/src/detect/host_devices.rs`）。2026-12-08 の「`-l` も Deny」「電源断は絶対 Deny」は撤回。

- 「ルールをただしくする以上に不要なルールを捨てる」
- 「safe forms は残し、$ を安全な形に加える」
- 「askはつかわないallowとする。」
- 「2は検査する」（interpreter 文字列の字面検査）、「3はallowのままとする」（範囲を絞った rm）
- 「rmを禁止にしたいわけはない、むしろallowにしたい、ただしシステムに害があるものだけをdenyしたい。
  そこの基準が達成できずguardだけする、品質がわるい」
- 判定不能（`/tmp` の別名、同一コマンド内の symlink、eval の中）は Deny、main 作業ツリーの破壊は Allow
  （逐語。**後半の「main 作業ツリーの破壊は Allow」は撤回済み**: 使命フィルタ節が正。上の §2 注記を参照）
- 「システムに害がある、かもしれない、ならdeny、明晰にするようにしないといけない」
- 「blastguardの指針として記録、記述しておいて」
- 「あとcommandはallowlistにしていたがこれを廃止し、denylistにする」
- 「fdiskとかformatとか、そういうのをまずは禁止していって」
- 「そういうのは禁止にいれて、要求したときに!で内容をだすような運用にしたい」

実装の現状（2026-12-08 時点）: main の blastguard は旧挙動のまま。指針への移行作業はブランチ
`wip/blastguard-discard-20261208` と intake 24cf39a3 / acbbc01f / 223f1998 / d817be98 で進める。

## 経緯（ユーザー裁定 2026-12-10、逐語）

- 「.claude以下の処理はallowでいい」（範囲の確認: 「~/.claude と repo .claude 両方」）
- 効果: `$HOME/.claude/**` と repo の `.claude/**` への書き込み・削除（`rm -rf` を含む。Bash と
  Write/Edit の両方）は Allow。§2 から「ホームの Claude 設定」クラスと `.claude/settings*.json` を外した。
  `.claude` ディレクトリそのもの（`rm -rf ~/.claude`）は本裁定で固定していない。
- 2026-12-22 の改訂: **削除に限り**、`$HOME/.claude` 本体と `~/.claude/*`、WSL から見た Windows の
  プロファイル `/mnt/<drive>/Users/<name>` 本体と直下のエントリは Deny。`~/.claude` の直下以下の削除は
  2026-12-10 裁定どおり Allow のまま。Windows ホームの深い場所と書き込みは変えない。正典は [blastguard-rm-claude-winhome.md](blastguard-rm-claude-winhome.md)。
  テスト: `tests/claude_dir_allow_red_20261210.rs`、`tests/orphan_plugin_cache_rm_red_20261210.rs`。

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

- `rm` の confined（安全 root 内の再帰 rm）: 検出器（`rules/rm.toml` の `rm-confined-ask`）は今も Ask を出すが、`rm-confined-ask` は `src/mission.rs` の `KEEP` に無い（`KEEP` の rm 系は `rm-system-harm` / `rm-home-asset` / `rm-system-dir-refusal` / `rm-protected-*` / `rm-quoted-glob-protected` / `rm-dotgit-link` / `rm-main-tree`）ので、使命フィルタ（`mission::apply`、「Never returns Ask」）が最終出力で Allow に解決する（2026-12-14 時点で確認。検出器の層だけを見るテスト fixture〈`tests/support/neutral_base.rs`〉は Ask を前提にしたまま）。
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
- **判定不能は Allow（§0 (b) の流し込みを除く）、hook の故障は Deny**: analysis limit は hook の故障ではなく KEEP 外なので Allow
  （未知構文・`$` 展開も KEEP 外なので Allow）。payload が読めない（`overlay-payload-unreadable`）・内部エラー
  （`overlay-internal-error`）・ルール読込失敗・panic（exit 2）は hook 自身の故障なので Deny
  （`Principle::Internal`）。
- **allowlist は存在しない（ユーザー裁定 2026-12-08、逐語:「あとcommandはallowlistにしていたがこれを
  廃止し、denylistにする」「allowlistは廃止」）**: コマンド語の allowlist（`ALLOW` / `TOOLS` / `GIT_SUB` /
  語ごとの option 表）も、構文の allowlist（安全形: 単純コマンド・`&&` 連鎖・pipe・subshell / 関数定義 /
  brace group の拒否など）も廃止し、`crates/blastguard/src/safe_shape.rs` と `mission::SAFE_SHAPE_ENFORCED`
  を**削除**した（backlog 225d0cdf の実装。0.2.1539 が全セッションの日常作業を止めたため 2026-12-08 に
  いったん停止していたもの）。Deny は §2 の system harm（使命フィルタ KEEP: System / Protected / Main /
  Internal）だけで、それ以外は未知の語・未知の構文も Allow、判定不能も Allow（§0 (b) の流し込みを除く）。残る除外（`/dev/null`、
  `diskutil list` 等）と静的解決の知識（純粋な reader の表、`/tmp` の別名）は denylist 側の誤検知防止であり、
  「載っていなければ止める表」ではない。
- **ディスク・パーティション・FS を壊すコマンド語は Deny（System）**:
  - **裁定 2026-12-08、逐語:
    「fdiskとかformatとか、そういうのをまずは禁止していって」）**: `fdisk` / `sfdisk` / `cfdisk` / `gdisk` /
    `cgdisk` / `sgdisk` / `parted`（引数を問わず**語ごと** Deny。ただし 2026-12-10 の裁定で読み取りの一覧形 `fdisk -l` / `parted -l` / `parted <dev> print` / `sgdisk -p` / `sfdisk -d` は Allow）、
    `mkfs` / `mkfs.*` / `mke2fs` / `mkswap` / `mkntfs` / `mkdosfs` / `newfs` / `newfs_*` / `format`、
    `diskutil` の `eraseDisk` / `eraseVolume` / `zeroDisk` / `secureErase` / `partitionDisk` / `reformat`（と `apfs`
    の削除系）、`wipefs`、`blkdiscard`、`hdparm --security-erase`、`dd of=/dev/<disk>` と `/dev/disk*` / `sd*` /
    `nvme*` への redirect・書き込み。`diskutil list` / `info` と `ls /dev` は Allow のまま。運用（裁定 2026-12-08、
    逐語:「そういうのは禁止にいれて、要求したときに!で内容をだすような運用にしたい」）: Deny の reason に
    `! cd <cwd> && <逐語のコマンド>` の 1 行を付け（`bang_run::overlay`）、Claude は代わりに実行せず、ユーザーが
    `!` で実行するかを決める。テスト: `crates/blastguard/tests/disk_destroy_denylist_20261208.rs`。
- **main の判定軸は「履歴から復帰できるか」**: Deny = main ref の破壊、宛先が main の force / delete /
  `+refspec` push、`git gc --prune` / `git reflog expire`（全 branch）、cwd / `-C` が main checkout のときの
  作業ツリー一括破棄（再帰・glob の rm、`git clean -f`、`git reset --hard`、`git checkout .`、
  `git worktree remove <main>`）。Allow = main への通常の merge / push、main checkout の単一ファイル
  の書き込み・編集・削除、linked worktree 内の作業ツリー操作。
  **「cwd / `-C` が main」は、コマンドごとに、そのコマンドが実際に動くディレクトリで判定する**
  （2026-12-11。`src/mission_line.rs`）。行を単純コマンドに分け（`sh -c` の中身・wrapper を含む）、
  `cd` / `pushd` / `env -C` / `git -C` を左から追ってコマンドごとの実行ディレクトリを決め、
  （破壊・書き込み対象の判定側では、`env` の chdir はどの綴りでも基準ディレクトリを「不明」にし、
  素の `env -C /絶対パス cmd` だけは `cmd` を `cd /絶対パス && cmd` と同じく**追加で**判定する
  — 追加なので判定を足すだけで緩めない。`..` は字面で畳む。`src/detect/env_chdir.rs`、
  backlog 4c9b5b32 items 27-35 / 29 / 50）
  realpath にしてから「最も近い `.git` が dir か」を見る（symlink 経由の main も main）。
  決まらない・存在しないディレクトリは payload の cwd として扱う。次のどれかに当たる行は、
  従来どおり**行全体を payload の cwd でも**判定する（見落として緩めない）: 解析できない行、`(` / `|` / `&` /
  `||`、`&&` と `;` の併用（`cd` が実行されないことがある）、`..`、`GIT_*` / `--git-dir` / `--work-tree` /
  `core.worktree`、`find` / `xargs` / `eval`、一覧に出たコマンド数より `git` / `rm` の語が多い行。
  既存の Deny（main 向け git 規則・保護ツリーの `rm`・`ast-deny-target` / `protected-path`）を手放すのは、
  行全体が**証明された形**のときだけ。それ以外は従来どおりの判定に、上の追加 Deny を足す。証明された形:
  (1) 単純コマンドを `&&` だけでつなぐ。`;`・改行・`||`・単独 `&`・グループ・波括弧・バッククォート・`$`・
  バックスラッシュ・glob・引用符・キーワード・代入・`..` を含まず、リダイレクトは `2>&1` と `2>/dev/null` だけ。
  パイプは後段が head / tail / cat / grep / wc のときだけで、パイプの中に `cd` を置かない。
  (2) 各コマンドは `cd 絶対パス`（実在するディレクトリ）、ls / pwd / echo / true、`rm`、
  `git [-C 絶対パス] サブコマンド`（status / log / diff / show / branch / reset / clean / checkout / restore /
  switch / `worktree remove`。サブコマンドの前に他のオプションを置かない。`--output`・`--git-dir` などを含む語は不可）。
  (3) 全ての `rm` の operand と作業ツリーを書き換える git が、realpath にして、main が実際に登録している
  linked worktree（`.git` が `gitdir: …/worktrees/…` のファイルで、その先の `gitdir` が逆向きに指し返す）の
  厳密な内側に着地する。作業ツリーを書き換えうるコマンド（git の破棄系・`worktree remove`）の後に
  `cd` / `rm` / `git -C` を置かない（確認済みのパスが変わりうる）。`worktree remove` の後に書き換えを置かない。
  `git worktree remove` だけは `;` を含む行でも、そのコマンド自身の operand（`.git` がディレクトリなら main）だけで判定する。
  テスト: `crates/blastguard/tests/main_discard_cwd_red_20261211.rs`・`main_discard_cwd_probe_20261211.rs`。
  egress（`curl` 単体。`| sh` も Allow。コマンド語 allowlist は廃止）・`.git` gitdir
  ポインタ削除・`~/.claude/projects` への書き込みは Allow。保護パス（gate 定義・
  `.git/hooks`・シェル初期化ファイル。`.claude/**` は保護しない）への書き込みは Ask も含め Deny。
- **main の単一ファイル Write/Edit/redirect/tee は Allow**（`filetool-main-tree-refusal`・
  `tee-main-tree` は `.git/` 内のときだけ KEEP）。
- 旧挙動（広い Deny/Ask）を固定する既存テストは本裁定と矛盾する。別途 backlog で整理する。

## 7. 追補: 追加の Deny（ユーザー裁定 2026-12-08、逐語）

実装は `src/project_policy.rs`（`mission::apply` が Allow に解決したものにだけ追加で掛ける。
追加専用）。構文解析は blastguard 自身の `detect::expand::policy_commands`（語ノード）。
テスト: `tests/settings_deny_vars_globs_20261208.rs`、`tests/git_inherited_env_20261208.rs`。

1. **settings.json からの Deny 追加** — 「settingsとかでdenyするコマンドは追加できるようにしたい。
   自分のrepoとかprojectの範囲で」。コマンドの cwd が属する git リポジトリ（linked worktree は
   main checkout と同じ repo）のルートの `.claude/settings.json` / `settings.local.json` の
   `permissions.deny` のうち `Bash(...)` 行だけを、Claude Code の書式（`Bash(fdisk:*)` は語境界の
   前置一致、`*` はワイルドカード、他は完全一致）で、各単純コマンド（`sudo` `env` `timeout` `nice`
   等のラッパー・`&&` `;` `|`・subshell・`sh -c` の中）に照合する。組み込みの Deny を外す手段は
   無い。読めない・壊れた・無い設定は無視する（「読めない設定は無視」）。reason に一致した
   ファイルと行を書き、`!` の行が付く。
2. **対象パスの位置にある変数は Deny** — 「変数は認めたくないけど」→「対象パスの位置だけ Deny」。
   対象パスの位置は `rm` 等の operand、`truncate` / `touch` / `mkdir` / `tee` の対象、`mv` `cp`
   `install` `ln` の宛先（`-t`）、`>` `>>` 等の redirect。値が静的に決まらない `$X` `${X}` `$(..)`
   バッククォートは Deny（「対象パスに値が決まらない変数がある」）。`$HOME` や `X=/tmp/a && rm -rf "$X"` は
   展開して通常の判定に回す。それ以外の位置（`echo $X`、`cargo test $ARGS`）は Allow。**これは
   「判定不能は Allow」に対する明示的で範囲の限られた例外**である。対象パスの位置は位置表
   （`TARGET_ROWS`）の行で表す: `rm` `rmdir` `unlink` `shred` `truncate` `touch` `mkdir` `tee`（全オペランド）、
   `cp` `mv` `install` `ln`（宛先）、`rsync`（最後のオペランド）、`chmod` `chown` `chgrp`（先頭の
   mode/owner を除くオペランド）、`dd of=`・`sort -o/--output`・`tar -C/--directory`・`curl -o/--output`・
   `wget -O`（キー付きの語・フラグ値）、`sed -i/--in-place`・`perl -i`（スクリプトを除くファイル）。
   `dd of=$X` と `sed -i ... $X` の穴は塞いだ（2026-12-08、`tests/target_var_holes_20261208.rs`）。
   キー付きの語（`of=$X`）は値が決まらないと語の文字列が失われるため、`PolicyCmd.argv_raw`
   （語の元テキスト）でキーを照合する。表に無い書き込みコマンドの変数は Allow のまま（既知の穴。
   新しい書き込み系コマンドは表に行を足す）。
3. **glob は全面 Deny** — 「あとglobはすべて禁止したい」。クォートされていない glob（`*` `?` `[..]`
   `**` extglob）は Bash コマンドのどの位置でも Deny。クォートされた文字列は glob ではない
   （`grep 'a.*b'`、`find . -name '*.rs'`）。判定はパーサーの語ノード（`Complexity::Glob`）で行い、
   文字列ヒューリスティックは使わない。ブレース展開は既存の扱いを維持。
4. **sudo は denylist** — 「sudoつかったときはdenyにして、その上で!で要望する。禁止リストおくりでいいか?」。
   `sudo` `doas` `pkexec` `sudoedit`、`su -c` は中身が何でも Deny（`sudo -l` / `-v` 含む）。
   1a6aaf198 の「sudo は allow に戻す」は撤回。reason に `! cd <cwd> && <コマンド>`。
5. **git の向き先の差し替えは denylist（Main の判定）** — 「4は環境変数を見る、あるいはrepoの
   環境変数の変更を禁止するとかでいいのでは?」。§2 の行を参照。`git -C <dir>` は Allow のまま。
   継承環境に既にあれば git コマンドは Deny 側（`shape::GIT_REDIRECT_ENV` を流用）。
6. **対象が決まらない xargs の再帰削除は Deny**（ユーザー裁定 2026-12-23、逐語:
   「対象が決まらない再帰削除だけ Deny (推奨)」）。パイプで渡された一覧を `xargs` が再帰 remover
   （`rm -r` / `-R` / `--recursive` / `-rf`）に渡し、渡す側が literal の `echo` / `printf`
   でないもの（`curl x | xargs rm -rf`、`ls | xargs rm -rf`、`echo "$X" | xargs rm -rf`、
   `find . | xargs rm -rf`）は Deny。決まった一覧（literal echo/printf）は mission filter の
   判定のまま。`find` は literal パスでも出力をファイルシステムが決めるので、再帰 remover に
   対しては決まった一覧ではない（ユーザー裁定 2026-12-23 追補、逐語:「Deny にする (推奨)」、
   backlog 74af2ff8。従来の「literal パスの `find` は決まった一覧」は superseded。非再帰の
   `find … | xargs rm -f` は不変）。
   消費側は正規化したコマンド先頭語で認識する: `xargs` に加え、`parallel` / `sem`、パス付き
   (`/usr/bin/xargs`)、`g` 接頭辞 (`gxargs`)、`|&` のパイプ、サブシェル `( ... )`・
   ブレースグループ `{ ...; }` の中の消費者（`ls | parallel rm -rf`、`ls |& xargs rm -rf`、
   `ls | (xargs rm -rf)`、`ls | { xargs rm -rf; }`、`ls | /usr/bin/xargs rm -rf`、
   `ls | gxargs rm -rf`）も Deny（backlog 7b80371b）。
   実装は `src/mission.rs` の `undetermined_recursive_xargs`（追加専用。Ask は出さない）。

## 凍結（2026-12-12）

ユーザー裁定（AskUserQuestion の回答、2026-12-12、逐語）: 「凍結して環境で縛る」

- blastguard は凍結する。許すのは system-harm の穴（KEEP 原則の System / Protected / Main、`src/mission.rs`）を塞ぐ修正だけである。
- それ以外の shape 単位のルール追加の要望は backlog に `frozen` タグで記録し、実装しない。
- 断片化検出 S7-D1 は保留（on hold）とする。
- 次は PLAN task 7（不可逆な操作を環境で縛る）を先に進める。第1増分は共有 remote への main への push（および main の削除）に、人間が発行する 60 分の grant を要求する仕組み（tag は gate しない）で、保証と限界は [push-grant.md](push-grant.md) に記す。

### 凍結の対象外: 波 2 B3 egress allowlist（ユーザー裁定 2026-12-23）

ユーザー裁定（AskUserQuestion の回答、2026-12-23、逐語）: 「凍結の対象外として進める (推奨)」。
選択肢の本文（逐語）: 「B3 は案件の profile で明示的に有効にする顧客環境向けの層で、凍結が止めた shape 単位のルール追加とは別、と裁定に追記します。」

- **対象**: `crates/blastguard/src/detect/egress_allow.rs`（want bca3a464、`docs/DESIGN-client-delivery.md` 波 2 B3、blastguard 0.2.1967 / harness-core 0.2.200）。凍結の例外は B3、および下の B5 に限る（B5 はユーザー裁定 2026-12-24 で追加）。ほかの波 2 項目を blastguard に入れるときは、改めて裁定を取る。
- **有効になる条件**: B1 profile 層（`<HOME>/.config/harness/profile/{baseline,user}.toml` と `scoped_dir(<HOME>/.config/harness/profile/repos, scope)/profile.toml`）のどれかが `[egress] allow = [..]` または `deny = ["egress"]` を書いたときだけ。どの層も書かなければ判定は変わらない（層ファイルが無ければ `LayerRead::Absent`）。profile は下記のネットワークコマンドを見つけた後にだけ読む。
- **Deny（rule id `egress`）**: `curl` / `wget` / `http` / `https`（httpie）/ `nc` / `ncat` / `netcat` / `ssh` / `scp` / `rsync`、URL 付きの `git clone|fetch|pull|push|ls-remote`、`git remote add|set-url` の宛先ホストが、合成した allow list の外にあるとき。宛先が決まらない（`$VAR`・`$(..)`・バッククォート・宛先なし・IPv6 literal・`curl -K`・`wget -i`・`git -c url.*`・ssh の proxy 系 option）ときも Deny。複合コマンドは宛先が 1 つでも外なら Deny。
- **合成**: 層をまたいで積集合（締める方向のみ）。repo 層は baseline を広げられない。`allow = []` は全ホストを拒否する。`deny = ["egress"]` はすべてのネットワークコマンド（名前付き remote を含む）を拒否し、どの層の `allow` よりも優先する。
- **ホストの照合**: 大文字小文字を無視し、末尾のドット・port・userinfo を落とす（`https://github.com@evil.test/` のホストは `evil.test`）。`*.example.com` はサブドメインだけに一致する（apex と `evilexample.com` には一致しない）。それ以外の pattern は完全一致。
- **判定不能**: 層が合成できない（壊れた TOML・型違い・未知キー・HOME を解決できない・git work tree の中で scope を解決できない）ときは、上のネットワークコマンドだけを Deny する（B4 と同じ。§3）。git work tree の外（cwd のどの祖先にも `.git` が無い）では repo 層が当てはまらないので、scope を解決できなくても repo 層は `Absent` として扱い、baseline と user の層だけで判定する（`detect/profile_layer.rs`）。
- **名前付き remote**: `git push origin` は URL を持たないので allow list の下では通す（remote の URL は git config から読まない）。これは判断であり、`tests/egress_allowlist_bca3a464_20261223.rs` が固定している。
- **対象外（主張しない）**: 列挙外の CLI（python/node の通信、`ftp`・`telnet`・`socat`・`aria2c`、pip/npm/cargo の registry 指定）、`xargs`、`git submodule`・`git lfs`、`git remote update`・`git archive --remote`・`git config remote.*.url`、名前付き remote が指す URL、curl のリダイレクト先。module 冒頭の "Not covered" と review R44-5 を参照。

### 凍結の対象外: 波 2 B5 依存導入の lockfile 準拠（ユーザー裁定 2026-12-24）

ユーザー裁定（AskUserQuestion の回答、2026-12-24、逐語）: 「B3 と同じ例外で blastguard に (推奨)」。
選択肢の本文（逐語）: 「profile 層に [deps] を足し、設定した案件だけで lockfile 準拠以外の install（npm install <pkg>、pip install <pkg>、cargo add など）を Deny。npm ci / pip install -r の lock / cargo build --locked は通す。凍結の例外を B5 にも広げると裁定に追記します。」

- **対象**: `crates/blastguard/src/detect/deps_lockfile.rs`（want 561f189e、`docs/DESIGN-client-delivery.md` 波 2 B5、blastguard 0.2.1969 / harness-core 0.2.202）。
- **有効になる条件**: B1 profile 層のどれかが `[deps]` に `lockfile_only = true` を書いたときだけ。どれかの層が true なら有効で、別の層の `false` は緩めない（締める方向のみ。`harness_core::profile::Profile::deps_lockfile_only`）。どの層も書かなければ判定は変わらない。profile は下記の install コマンドを見つけた後にだけ読む。`lockfile_only` が bool でない・`[deps]` にキーが無い・未知キーは層が Undetermined になる。
- **Deny（rule id `deps`）**: `npm install|i|add <pkg>` と裸の `npm install`、`yarn add`、`pnpm add`、`--frozen-lockfile` / `--immutable` の無い `yarn`・`yarn install`・`pnpm install`、`pip|pip3|python -m pip|uv pip install` の package 引数と `-e`（ローカルでも Deny）、`uv add`、`poetry add`、`cargo add`、`cargo install`、`gem install`、`bundle add`、`--frozen` / `--deployment` の無い `bundle install`（と裸の `bundle`）、`go get`。lockfile を介さず取得・実行・更新する経路（want c005c9b3、review R50-3）: `npx <pkg>`・`npx -y <pkg>`（`npx --no-install <bin>` は通す）、`pnpm dlx`、`yarn dlx`、`bunx`、`bun add|x|update` と `--frozen-lockfile` の無い `bun install`（裸の `bun install` も）、`deno add`、引数付きの `deno install <url>`、`pipx install|run|upgrade|inject|reinstall`、`uvx`、`uv tool run|install|upgrade`、`npm|pnpm update|up|upgrade`、`yarn up|upgrade`、`cargo update`、`go install <mod>@<ver>`、`xargs [opts] CMD...`（CMD を「stdin の語が 1 つ付く」ものとして同じ規則で判定するので `xargs npm install`・`xargs -n1 pip install` は Deny）。コマンド語は B3 と同じ正規化（`env` / `command` 前置・絶対パス・`bash -c` の中身）。複合コマンドは 1 つでも該当すれば Deny。
- **Deny に追加（want 3a134985、review R57-1）**: 取得して実行する・lockfile を再解決する残りの経路。`npm exec|x|create|init|innit`（`npm init <initializer>` と裸の `npm init` を含む）、`pnpm exec|create`、`yarn create`、`bun create`、`npm install-test|it`、`pip|pip3|python -m pip download`、`uv lock --upgrade|-U|--upgrade-package`。同じ正規化・`xargs`・複合コマンドの規則に乗る。
- **通す（上記の追加に対して）**: `npm install-ci-test|cit`、裸の `uv lock`、`uv sync --frozen`。
- **通す**: `npm ci`、`yarn|pnpm install --frozen-lockfile`（`--immutable`）、`pip install -r FILE`、`cargo build|fetch --locked`、`bundle install --frozen`、`go mod download`、install 以外のすべて。
- **判定不能**: package 引数がシェル展開（`$PKG`・`$(..)`・バッククォート。`pip install -r $FILE` も同様）のときは読めないので Deny。層が合成できない（壊れた TOML・型違い・HOME / scope 解決不能）ときは、上の install コマンドだけを Deny する（B3/B4 と同じ。§3）。
- **判断（測れないので判断で決めた。事後確認の対象）**: キー名 `[deps] lockfile_only`、裸の `npm install` / `yarn install` / `bundle install` を lockfile を書き換えうるものとして Deny する線引き、`pip install -r FILE` を「lock」として通すこと（`--require-hashes` の有無や FILE の中身は見ない）。
- **verb の前の値付き global flag と uv の upgrade 綴り（want 4b95b53e、review R62-1/2、blastguard 0.2.1975）**: `pip --cache-dir d download x`・`pip --proxy p install x`・`pip --python /x/y install x`・`python3 -m pip --cache-dir d install x` のように verb の前に値を取る flag（`--cache-dir --proxy --timeout --python --log --retries --cert --client-cert --exists-action --trusted-host` ほか。`--opt=value` 形も）が来ても verb を見抜いて Deny。列挙外の長い flag の直後の語は値かもしれないので verb と見なさず読み進める（install/download が続けば verb）。uv は `--directory --project --cache-dir --config-file --python/-p --color --allow-insecure-host` などの値付き global flag を飛ばして subcommand を見る（`uv --directory d add x`、`uv --cache-dir d pip install x`）。先頭の語が既知の subcommand でなければ、positional の中の最初の `add|lock|sync|pip|tool` を採る（判定不能は制限側）。`uv lock` と `uv sync` は `--upgrade[=..]`・`-U`・`--upgrade-package[=..]`・`-P`・`-P<pkg>`（短 flag の束の中の `U`/`P` も）で Deny。裸の `uv sync`・`uv sync --frozen`・`uv lock` は通す。RED ヘッダ（逐語）: 「`uv sync --upgrade` / `-U` は lockfile を越えて再解決するので deny（`uv lock --upgrade` と同じ理由）。裸の `uv sync`・`uv sync --frozen` は allow のまま。」これは測れないので判断で決めた（可逆。事後確認の対象）。profile 無しでは判定は変わらない。
- **`uv pip` の値付き短 flag（want 5c4cbcf8、review R63-1/3、blastguard 0.2.1977）**: `uv pip -p 3.12 install requests`・`uv pip -p p install x`・`uv --directory d pip -p 3.12 install x` は、列挙外の短 flag（`-p`）の直後の語（`3.12`）を verb と読んで素通りしていた。verb の前の列挙外 flag（長短とも、`=` なし）の直後の非 flag 語は値かもしれないので verb と見なさず読み進める（`install`/`download` が続けば verb）。対照（`uv pip -p 3.12 install -r requirements.txt` 等）は通す。profile 無しでは判定は変わらない。
- **対象外（主張しない）**: 列挙外のパッケージマネージャ（pipenv・conda・brew・composer 等）、`npm uninstall`、`go install ./local` などの `@` の無い go install、`go mod tidy`、裸の `uv sync` / `uv sync --frozen`（`--upgrade` 系は下の want 4b95b53e で Deny）、`poetry install|update`、`xargs` 経由のうち上の規則に載らない command（`xargs sh -c ...` の中身など）、コマンド語が変数のもの、lockfile の実在や manifest との整合、requirements ファイルの中身（未固定の package を含みうる）。module 冒頭の "Not covered" を参照。

