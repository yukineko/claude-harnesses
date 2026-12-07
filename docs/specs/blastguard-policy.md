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
  - 到達を**排除できない**（静的に解決できず、§2 に届く可能性が残る）→ Deny
    （CLAUDE.md §3「判定不能は制限側」）。
  - 到達しないことを**示せる** → Allow。対象が完全に確定していなくてもよい
    （例: 自分の worktree / スクラッチの中に閉じた相対パス）。
- **Ask は使わない。** 判定は Allow か Deny のどちらかで返す（例外: /flow driver の扱い、
  hook payload が読めない場合）。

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
