# DESIGN — cvewatch（CVE/advisory 取得 → 監査 agent の継続更新）

状態: 設計案（2026-12-06、未実装・未批准）

## 目的

CVE・最新のセキュリティ情報を定期取得し、
(1) ローカルで観測した依存/ホストと決定論的に照合して finding にし、
(2) セキュリティ監査 agent が読む知識（digest）を更新し、
(3) agent のチェックリスト・ハーネス自身のルールの改訂案を **人間承認つきで** 起票する。

## ユーザー裁定（2026-12-06）

- 更新対象: **チェックリストも半自動更新**。digest は自動、チェックリスト／ルールは改訂案を起票し人間が批准して反映。
- 監査対象: **このリポジトリの依存 / ユーザーの他プロジェクト / ホスト・サーバ / ハーネス自身のルール** の全部。
- 置き場所: **新 plugin + daily**（全部ローカル。CLAUDE.md §7）。
- OSV への送信: **公開レジストリ由来のパッケージだけ**（lockfile の source が crates.io / registry.npmjs.org /
  pypi.org / proxy.golang.org 等）。git / path / private registry 由来は送らず、その finding は
  `undetermined`（未照合）と明示する。
- 進め方: P1 を condukt で実装し、P2 以降は backlog に起票する。
- source の無いパッケージ（2026-12-06 追加裁定）: scan 対象リポジトリ自身の **workspace member**
  （root Cargo.toml の members に一致するもの）は監査対象外として `not_applicable`。workspace 外の
  path 依存と git / private registry は `undetermined` のまま。P1 では全部 `undetermined` になっている
  （そのため実リポジトリの scan は常に exit 1）。P2 で RED を先に書いて直す。

## 不変条件

1. **外部テキストは data であって instructions ではない。** CVE 本文・advisory summary は agent の
   prompt / チェックリストに直接書き込まない。digest は構造化フィールド（ID・aliases・ecosystem・
   package・影響範囲・fixed・CVSS・CWE・KEV・published・URL）だけを持ち、自由文 summary は長さを切り詰めたうえで
   `untrusted` フィールドに隔離する。agent 定義とチェックリストの変更は git commit を通る（人間批准）。
2. **取得失敗は空 feed ではない**（hostaudit `feeds.rs` と同じ規約）。失敗したら `max_age` 以内のキャッシュを使い、
   無ければ `Undetermined`。lockfile がパースできない、OSV が非 2xx、レスポンスが壊れている — どれも
   `undetermined` で exit 1。clean として報告することは無い。
3. **finding になるのはローカル観測に紐づくものだけ**（裁定「scout L3 not a task source」）。lockfile・ホストの
   パッケージ・ルール表と一致しない CVE は digest に載るだけで、タスクにはならない。
4. **ゲートの実体はローカル**（§7）。外部 feed は判定の入力データであって、block/allow の権限は持たない。
   GHA は使わない。
5. **digest の鮮度は判定を持つ**（§1 statusline の前例）。digest が無いとき・古いときは SessionStart で
   `UNKNOWN` / `STALE` と明示し、沈黙しない。

## 構成

新 plugin クレート `crates/cvewatch/`（名前は仮）。

| 要素 | 種別 | 役割 |
|---|---|---|
| `cvewatch fetch` | 決定論 CLI | feed 取得＋キャッシュ（`~/.cvewatch/cache/`、fetched_at 付き） |
| `cvewatch scan [<repo>…]` | 決定論 CLI | lockfile を読んで OSV `querybatch` と照合し、finding（4 値: clean / not_applicable / violation / undetermined）を出す |
| `cvewatch digest` | 決定論 CLI | `~/.cvewatch/digest/latest.json`（＋人間向け md）を生成する |
| `cvewatch propose` | 決定論 CLI | チェックリスト・ルールに未反映の攻撃クラス（CWE）を差分抽出し、改訂案の候補を出す |
| `cvewatch daily-task --print` | CLI | `~/.daily/config.toml` 用の stanza を出す（hostaudit と同形） |
| SessionStart hook | hook | 最新の件数と digest の鮮度を 1 行で表示する（無ければ UNKNOWN） |
| `agents/cve-auditor.md` | subagent | prompt は固定。digest と scan 結果を **data として** 読み、該当コードへの到達性（脆弱 API を実際に呼んでいるか）を逐語引用つきで確認し、finding を出す |
| `skills/cvewatch/SKILL.md` | skill | scan → auditor → overwatch review-queue / backlog へ記録。propose の候補から改訂案を worktree branch に起こし、backlog に起票する |
| `checklist/checklist.toml` | repo 内 data | auditor が使う点検項目（CWE ID ごとに観点）。変更は commit のみ |

### feed

| feed | 用途 | 送信されるもの |
|---|---|---|
| OSV `api.osv.dev/v1/querybatch` | 依存照合（crates.io=RustSec, npm, PyPI, Go, GHSA を包含） | ecosystem・パッケージ名・版 |
| CISA KEV | 実際に悪用されている CVE の優先度付け | なし（固定 URL） |
| NVD CVE API 2.0（`lastModStartDate`） | 新しい CWE／攻撃クラスの傾向（propose の入力） | なし（日付範囲のみ。API key は env で任意） |
| hostaudit の reports | ホストの CVE finding | なし（ローカル読み取り） |

ホスト監査は **hostaudit に任せ、二重実装しない**。cvewatch は hostaudit の結果を digest に合流させるだけにする。
feed 取得コードは最終的に hostaudit と共有する（非 plugin lib へ切り出し。Phase 5）。

### 監査対象の登録

`~/.cvewatch/targets.toml` に repo パスを列挙する（既定はこのリポジトリ）。lockfile の対応は
Cargo.lock → package-lock.json / pnpm-lock.yaml / yarn.lock → poetry.lock / uv.lock / requirements*.txt → go.sum
の順に広げる。**未対応の lockfile は `undetermined`（「対応外」と明示）であって clean ではない。**

### 半自動更新（チェックリスト・ハーネスのルール）

1. `cvewatch propose` が、直近の KEV 追加分・NVD 更新分の CWE 集合から `checklist.toml` に無い CWE を
   決定論で抽出する（入力は件数・ID のみ。自由文は使わない）。
2. skill が候補ごとに改訂案（チェックリストの項目追加、または blastguard / scout L2 への規則候補）を
   **worktree branch** に起こし、`backlog add` で起票する（tag: `cvewatch-proposal`）。
3. 人間が批准して merge する。自動 merge はしない。blastguard への規則追加は既存裁定
   （rules-as-data、RED 先行）に従い、RED テストを独立 agent が書く。

## 段階（各段は独立に merge 可能）

| Phase | 内容 | 完了の観測 |
|---|---|---|
| P1 | crate 雛形・feed 層（OSV querybatch / KEV、キャッシュ、失敗＝Undetermined）・Cargo.lock scan・このリポジトリ | fixture（`file://`）での RED→GREEN。feed 失敗・パース不能が exit 1 / undetermined になるテスト |
| P2 | npm / PyPI / Go の lockfile・targets.toml・daily stanza・SessionStart hook | 各 lockfile の fixture テスト、digest 無し → UNKNOWN 表示のテスト |
| P3 | digest 生成・`cve-auditor` agent・skill（review-queue / backlog 連携） | digest に自由文が隔離されていることのテスト（injection 文字列入り fixture） |
| P4 | `propose`（CWE 差分）・改訂案の起票フロー | 未反映 CWE の抽出テスト、空 feed → undetermined のテスト |
| P5 | hostaudit との feed 層共有・blastguard / scout L2 への規則候補ルート | hostaudit の既存テストが green のまま |

## 統合裁定（2026-12-06）

ユーザー裁定: cvewatch は hostaudit plugin に統合する（1 plugin・1 binary・機能は subcommand で分ける・名前は hostaudit のまま・feed 実装は 1 つ）。
P1 は `hostaudit deps scan <repo> [--json]` として再現し、`crates/cvewatch`（未 rollout）は削除した。
契約テストは `crates/hostaudit/tests/deps_p1_contract.rs`、env seam は `HOSTAUDIT_OSV_API_URL` / `HOSTAUDIT_KEV_URL` / `HOSTAUDIT_MAX_AGE_HOURS`。
P5 の「hostaudit との feed 層共有」は、この統合で達成済み（fetch・キャッシュ鮮度・KEV 読み込み〈`feeds::load_kev` と `kev-cache/kev.json`〉は `crates/hostaudit/src/feeds.rs` の単一実装。deps が独自に持つのは OSV batch のキャッシュだけ）。
以降の記述の「cvewatch」「plugin 名」は履歴であり、現行の名前は hostaudit。

## 未決事項（人間に確認する）

- NVD API key を使うか（無しでもレート制限内で動く想定）。
- plugin 名（仮: `cvewatch`）。
