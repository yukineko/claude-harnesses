# cvewatch

Claude Code ハーネス向けの決定論的 CVE/advisory 監視。P1 は repo の `Cargo.lock` を
OSV と CISA KEV に照合する。設計: `docs/DESIGN-cvewatch.md`。

## CLI

```
cvewatch scan <repo> [--json]
```

レポートを出力する（人間向けテキスト、`--json` で JSON: `repo`・`status`・`findings[]`。
各 finding は `package`・`version`・`status`・`osv_ids`・`kev`・`reason`）。

### 終了コード

| code | 意味 |
|---|---|
| 0 | `clean`、または `not_applicable`（`Cargo.lock` なし） |
| 1 | `violation` または `undetermined` |
| 2 | 使い方の誤り（サブコマンド無し/不明、未知のフラグ、`<repo>` の欠落/余分） |

状態は 4 値: `clean` / `not_applicable` / `violation` / `undetermined`。全体の状態は
finding の最悪値（violation > undetermined > clean）。

## 送信内容（何をどこへ送るか）

* OSV（`CVEWATCH_OSV_URL`、既定 `https://api.osv.dev`）: `POST <base>/v1/querybatch` を 1 回
  （body は `{"queries":[{"package":{"name","ecosystem":"crates.io"},"version"}]}`）、
  続けて報告された脆弱性 id ごとに `GET <base>/v1/vulns/<id>`。送るのは lockfile の `source` が
  厳密に `registry+https://github.com/rust-lang/crates.io-index` または
  `sparse+https://index.crates.io/` のパッケージの名前と正確なバージョンだけ。
  git・path（`source` 無し）・他レジストリのパッケージは送らず、reason に "not queried" を含む
  `undetermined` になる。注意: workspace メンバー crate は `source` が無いので
  "not queried" の `undetermined` になり、workspace repo のスキャンはその理由で exit 1 になる。
* KEV（`CVEWATCH_KEV_URL`、既定は CISA の known-exploited-vulnerabilities JSON）: 単純な GET。
* 直近の OSV クエリの body は `<home>/last-osv-query.json` に書かれる。
* HTTP は `curl -fsSL`。判定は curl の終了ステータスで行い、stdout だけでは判定しない。

## 環境変数（seam）

| 変数 | 意味 |
|---|---|
| `CVEWATCH_HOME` | 状態ディレクトリ（既定 `$HOME/.cvewatch`。`HOME` も無ければ `<tmp>/cvewatch`） |
| `CVEWATCH_OSV_URL` | OSV の base。`https://...` はネットワーク、`file://<dir>` は `<dir>/querybatch.json` と `<dir>/vulns/<id>.json` を読む |
| `CVEWATCH_KEV_URL` | KEV フィード。`https://...` または `file://<path>` |
| `CVEWATCH_MAX_AGE_HOURS` | キャッシュ最大年齢。既定 24、1..=168 に clamp（解釈不能な値は 1） |

キャッシュ: `<home>/cache/osv.json` と `<home>/cache/kev.json`（各 `fetched_at` 付き）。
`~/.cvewatch/config.toml` は未実装。

## fail-closed 規則

* fetch 失敗（curl 非 0・ファイル無し・JSON 破損・形が違う）は決して「空のフィード」にならない。
  最大年齢以内のキャッシュにフォールバックし、無ければ OSV 側の finding は `undetermined`、
  KEV は `unknown` になる。
* OSV の `results` 件数がクエリ数と異なる場合はバッチ全体の fetch 失敗として扱う
  （最大年齢以内のキャッシュを優先、無ければ `undetermined`）。`next_page_token` がある場合は
  該当パッケージが `undetermined`。
* 空の KEV フィード（または空の KEV キャッシュ）はエラーで `kev` は `unknown`、キャッシュもしない。
  パッケージが 0 件の `Cargo.lock` は `clean` ではなく `undetermined`。
* OSV が id を返したのに `vulns/<id>.json` が無い/壊れている: `violation`。id は `osv_ids` に残り、
  `kev` は `unknown`（`no` にはしない）。
* KEV は OSV が報告した CVE の分類にだけ使う。脆弱性の無いパッケージは KEV 不通でも `clean`（exit 0）。
  脆弱なパッケージで KEV 不通なら `violation`、`kev: unknown`、reason に KEV を明記。
* `Cargo.lock` が読めない/解析できない場合は `undetermined`（`not_applicable` にはしない）。
* 判定は `harness_core::verdict::Verdict`。`Clean` 以外は exit 1。
* キャッシュや `last-osv-query.json` の書き込み失敗は stderr の警告のみ（判定入力ではなく、
  フォールバック/監査記録のため）。

## 未実装（P2-P5）

P2 npm/PyPI/Go lockfile・targets.toml・daily stanza・SessionStart hook、P3 digest・`cve-auditor`
agent・skill、P4 `propose`（CWE 差分）、P5 hostaudit との feed 共有・規則候補ルート。
いずれもまだ存在しない。
