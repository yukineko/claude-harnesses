# リモート relay 設置ガイド — 自分の VPS で Ask を中継し、複数マシンをつなぐ

対象読者: 操作者 1 人（自分の VPS と複数の PC を持つ人）。設計の一次資料は
`docs/specs/remote-coordination.md`（以下「spec」）。この文書は手順書であり、設計の根拠は spec を読むこと。

## 検証状況の凡例（先に読む）

この文書は、次の範囲だけを実際に確認して書いた。

- 確認済み: `cargo build -p relay -p backlog` が通ること。`backlog remote --help` / `enroll --help` / `sync --help` /
  `asks --help` / `answer --help` / `backlog ask park --help` の出力。`relay serve` の引数
  （`crates/relay/src/main.rs` の引数解析・定数・allowed_signers 検証・HTTP ルートを読んだ）。
  ファイル配置と allowed_signers の書式（`crates/backlog/src/remote_trust*.rs`、
  `crates/backlog/tests/remote_r6_https.rs`・`remote_r8_human_cli.rs`、`crates/relay/tests/r5_relay.rs` を読んだ）。
- **未確認（この文書の著者は実行していない）**: 実 VPS への配備、systemd unit、Caddy / nginx の設定、ファイアウォール、
  cron / launchd、FIDO 鍵での署名、ここに書いた手順を頭から通しで実行すること。該当箇所には「未検証」と明記した。
  spec §10 の U4（公開 IP 運用負荷）は今も未測定である。
- `relay --help` は存在しない（`unknown argument --help` で終了コード 2、usage 1 行だけを出す）。

## 1. 全体像

```
 マシン A (PC)         マシン B (PC)         マシン C (VPS 上でも可)
 ~/.harness/remote/ + システム側    ~/.harness/remote/    ~/.harness/remote/
  machine-id            machine-id            ...
  machine-key (秘密)    machine-key
  trusted-keys          trusted-keys
   (人間の回答鍵の公開鍵)
      │ backlog remote sync      │                       │
      │  (マシン鍵で署名した HTTPS リクエスト)            │
      └──────────────┬───────────┴───────────────────────┘
                     ▼  https://relay.example.com
              ┌──────────────────────────┐
              │ リバースプロキシ (TLS 終端) │  443
              └────────────┬─────────────┘
                           ▼  http://127.0.0.1:8787
              ┌──────────────────────────┐
              │ relay serve               │  data-dir: outbox-published/ answers/ status/ nonces/
              │ allowed_signers           │  (マシン鍵 N 本 + 人間の回答鍵 1 本)
              └────────────▲─────────────┘
                           │ backlog remote asks / answer
                  人間の PC (回答鍵を持つ。FIDO 鍵を推奨)
```

流れ（spec §5）: マシンが `backlog ask park` で質問を保存 → `backlog remote sync` が open な ask を relay へ publish →
人間が別の PC で `backlog remote asks` で一覧を見て `backlog remote answer` で署名つき回答を送る → 次の `sync` がその回答を取得し、
**マシン側で署名・質問ダイジェスト・ラベル・期限・nonce を検証してから** ask を answered にする。

## 2. ローカルに残るもの / relay がやること

| | 担当 | 根拠 |
|---|---|---|
| gate の判定（block / allow）、push grant、`ratify` | **各マシンのローカル gate のみ**。relay は決して行わない | spec §2、`CLAUDE.md` §7 |
| 回答の正否の検証 | **各マシン**（`backlog remote sync` が in-process で検証）。relay は回答を判定せず運ぶだけ | `crates/relay/src/main.rs` 冒頭 doc |
| ローカルでの回答（`AskUserQuestion` / `[mux-ask]` hook） | 常に残る。relay が落ちても変わらない | spec §1・§4.5 |
| ask / 回答 / status の運搬、署名による受付の絞り込み | relay | 同上 |

relay はあくまで advisory な運搬路である。relay が到達不能でも失うのは「リモートから答えられること」だけで、何も許可されない。
relay は VPS ごと撤去できる（撤去後もローカル動作は無変更）。

## 3. VPS 側

前提: Linux VPS、`ssh-keygen`（OpenSSH 8.0 以上。relay は `ssh-keygen -Y verify` を子プロセスで呼ぶ）、公開 IP、ドメイン名（TLS 用）。

### 3.1 relay のビルドと配置

```
git clone <このリポジトリ> && cd harness
cargo build --release -p relay
sudo install -m 0755 target/release/relay /usr/local/bin/relay
```

（`cargo build -p relay` がデバッグビルドで通ることは確認済み。`--release` と `install` は未検証。）

### 3.2 データディレクトリ

```
sudo useradd --system --home /var/lib/harness-relay --shell /usr/sbin/nologin relay
sudo mkdir -p /var/lib/harness-relay /etc/harness-relay
sudo chown relay: /var/lib/harness-relay
```

relay は起動時に `data-dir` 配下へ `tmp` `nonces` `outbox-published` `answers` `status` を作る（コード確認済み）。
`nonces` は再起動後も保持される（使用済み nonce を永続化する設計）。

### 3.3 allowed_signers

`/etc/harness-relay/allowed_signers` に **マシン鍵ごとに 1 行 + 人間の回答鍵 1 行** を書く。書式（テストの実例と relay の検証コードに基づく）:

```
<machine-id> namespaces="harness-machine-v1@yukineko" <マシン公開鍵の1行>
human namespaces="harness-answer-v1@yukineko" <人間の回答公開鍵の1行>
```

規則（`crates/relay/src/main.rs` の `parse_allowed_line`。違反があると **relay は起動を拒否する**）:

- principal は単一の id（`[A-Za-z0-9._-]`）。ワイルドカード・複数指定・否定は不可。
- `namespaces=` はちょうど 1 つで、`harness-machine-v1@yukineko`（マシン鍵）か `harness-answer-v1@yukineko`（人間の回答鍵）のどちらか。
  wildcard・リスト・cert-authority は不可。
- マシン鍵の principal は、そのマシンの `machine-id`（システムパス側）の 1 行目と**同じ文字列**にする（マシンは自分の id の領域にしか触れられない）。
- マシン鍵は自分の outbox と answers のみ、人間の回答鍵は MCP ツール（`list_asks` / `get_status` / `submit_answer`）のみ呼べる。

allowed_signers は relay が 1 リクエストごとに `ssh-keygen` へ渡す（コード上は毎回ファイルを指定している）ため、
マシンを足すときにファイルへ追記すれば反映されるはずだが、再起動なしで反映されることは**この文書の著者は実行して確認していない**。
不安なら `systemctl restart harness-relay`。

### 3.4 起動と systemd unit

relay の引数（ソース確認済み。`--help` は無い）:

```
relay serve --listen ADDR --data-dir D --allowed-signers F [--status-stale-secs N]
```

`--status-stale-secs` は status スナップショットを stale（= `unknown`）とみなす秒数で、既定 900、正の整数。

`/etc/systemd/system/harness-relay.service`（例。**未検証**）:

```
[Unit]
Description=harness remote ask relay
After=network-online.target

[Service]
User=relay
ExecStart=/usr/local/bin/relay serve --listen 127.0.0.1:8787 --data-dir /var/lib/harness-relay --allowed-signers /etc/harness-relay/allowed_signers
Restart=on-failure
NoNewPrivileges=true
ProtectSystem=strict
ReadWritePaths=/var/lib/harness-relay

[Install]
WantedBy=multi-user.target
```

relay は平文 HTTP/1.1 のみ話す（TLS は自前で持たない）。**必ず 127.0.0.1 に bind し、公開面はリバースプロキシだけにする。**
起動すると標準出力に `listening 127.0.0.1:8787` を出す（コード確認済み）。

### 3.5 TLS リバースプロキシ（例。ここでは動作を試していない）

Caddy の例（**未検証**）。証明書は Let's Encrypt が自動取得される想定:

```
relay.example.com {
    reverse_proxy 127.0.0.1:8787
}
```

nginx の例（**未検証**。証明書は certbot 等で別途用意）:

```
server {
    listen 443 ssl;
    server_name relay.example.com;
    ssl_certificate     /etc/letsencrypt/live/relay.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/relay.example.com/privkey.pem;
    client_max_body_size 2m;
    location / { proxy_pass http://127.0.0.1:8787; }
}
```

注意: relay の本文上限は 1 MiB。リクエスト署名は URL パス・本文ハッシュを含むため、プロキシでパスや本文を書き換えない（署名検証が失敗する）。
`backlog remote sync` は https を **システムの `curl`** で話し、CA 検証を常に有効にする（`--proto =https`・リダイレクト不追従）。
そのため、公開 CA の証明書（Let's Encrypt 等）なら追加設定は不要。自前 CA を使うときだけ `--relay-ca FILE` を渡す
（この経路の https は `remote_r6_https.rs` が openssl で作った CA とサーバ証明書でテストしているが、本番の公開 CA での動作は未検証）。

### 3.6 ファイアウォール（例。未検証）

公開するのは 443 だけ。relay のポート（8787）は外へ開けない。

```
sudo ufw allow 22/tcp
sudo ufw allow 443/tcp
sudo ufw enable
```

レート制限・ログ回転・証明書更新の運用は spec の U4 として未測定。relay 自身は同時接続 64・ヘッダ 16 KiB・本文 1 MiB・
タイムスタンプ窓 ±300 秒などの上限を持つ（コード確認済み）。**マシンの時計が 5 分以上ずれると全リクエストが拒否される**ので NTP を有効にすること。

## 4. 各マシン側

以降はマシンごとに繰り返す。置き場所は 2 つに分かれる（spec §14、2026-12-23 のユーザー裁定）:
**信頼鍵ストア**は root 所有のシステムパス（macOS `/private/etc/harness/remote/`、Linux `/etc/harness/remote/`）、
**ユーザー状態**は `~/.harness/remote/`（`HOME` が無いと動かない）。信頼鍵ストアはユーザー権限では書けず、
検証側（`backlog ask apply-signed` / `fde remote-apply`）は所有者・モード・symlink を毎回検査して、満たさなければ sudo コマンド付きで拒否する。
（この分離は実装と自動テストで確認済み。実機の `/private/etc` に root で書く通し手順は、この文書の著者は**未検証**。）

```
システムパス（root 所有。macOS は /private/etc/harness/remote/、Linux は /etc/harness/remote/）
  machine-id        このマシンの id（1 行目のみ使う）
  trusted-keys      人間の回答公開鍵の登録簿
  revoked-keys      失効した fingerprint の墓石

~/.harness/remote/（ユーザー状態）
  machine-key       マシン鍵の秘密鍵（relay へのリクエスト署名用）
  outbox/           未送信の publish（失敗時の再送待ち）
  inbox/            適用済み回答の控え
  quarantine/       拒否された回答の控え
  nonces/ 等         使用済み nonce の記録（R2。ディレクトリ名・形式は未確認）
```

### 4.1 machine-id

```
sudo mkdir -p /private/etc/harness/remote            # Linux は /etc/harness/remote
sudo chown root /private/etc/harness/remote
sudo chmod 0755 /private/etc/harness/remote
printf 'laptop-a\n' | sudo tee /private/etc/harness/remote/machine-id
sudo chown root /private/etc/harness/remote/machine-id
sudo chmod 0644 /private/etc/harness/remote/machine-id
mkdir -p ~/.harness/remote                            # ユーザー状態（machine-key / nonces 等）
```

（`/etc` と `/private` の親ディレクトリも root 所有・group/world 書き込み不可・非 symlink でなければ検証側が拒否する。
macOS の標準状態でそうなっていることは、この文書の著者は**未確認**。）

id は relay の allowed_signers の principal と一致させる。使える文字は `[A-Za-z0-9._-]`（relay 側の制約）。
`/` を含む・空・`.`・`..` はマシン側が拒否する。

### 4.2 マシン鍵の生成

```
ssh-keygen -t ed25519 -N '' -C laptop-a -f ~/.harness/remote/machine-key
chmod 600 ~/.harness/remote/machine-key
```

パスフレーズなしで作るのは、sync を無人（cron / launchd）で回すため。**このディスク上の鍵は同じマシンで動く model にも読める**
（spec §4.1 D1）。だからこの鍵では「回答の署名」をしない。マシン鍵は relay への到達を絞り込むだけで、gate 判定の権限を持たない。
`ssh-keygen -Y sign` を無人で呼ぶため、`ssh-agent` なしで鍵を読める必要がある。

### 4.3 relay の allowed_signers にこのマシンを登録

`~/.harness/remote/machine-key.pub` の 1 行を、VPS の allowed_signers にマシン用の 1 行として追記する（3.3 の書式）:

```
laptop-a namespaces="harness-machine-v1@yukineko" ssh-ed25519 AAAA... laptop-a
```

公開鍵を目視で確認してから追記する。リモートからの自動登録経路は無い（spec §4.1）。

### 4.4 人間の回答鍵を trusted-keys に登録

人間が答えに使う鍵は別に作る。ディスクの平文鍵にしない。**推奨は FIDO 鍵**（人間の在席操作を要求する）:

```
ssh-keygen -t ed25519-sk -O verify-required -f ~/.ssh/harness-answer
```

（コマンドの形はユーザー指示と OpenSSH の仕様に基づく。この文書の著者は FIDO 鍵で実行しておらず、
`backlog remote answer` が `-sk` 鍵で署名できることも**未検証**。）

各マシンで、人間の回答公開鍵の fingerprint を**目視確認して**登録する:

```
ssh-keygen -lf harness-answer.pub
sudo backlog remote enroll --kind answer --key-file harness-answer.pub --fingerprint SHA256:xxxx --storage presence-required
```

`enroll` / `revoke` は実効 uid が root でないと何も書かずに拒否する（`sudo` が必要。spec §14.4）。ファイルは 0644、ディレクトリは 0755 で原子的に書かれる。
`backlog remote list` は読むだけなので sudo は要らない。

- `--fingerprint` は `ssh-keygen -lf` の出力と照合され、一致しなければ登録されない（コード確認済み）。
- `--kind answer` は `--storage presence-required` が無いと拒否される（コード確認済み）。
- **重要: `--storage presence-required` は自己申告である。** backlog はこの鍵が本当に FIDO 鍵や生体認証で保護されているかを
  観測できない（spec §12「測れない」）。あなたがそう保管していると宣言するだけで、平文ディスクの鍵に付けても通る。
  だから FIDO 鍵を実際に使うこと。
- `--kind machine` も存在する（trusted-keys に machine 種別として登録する。この relay 経路での用途は本ガイドでは未確認）。
- 失効: `sudo backlog remote revoke --fingerprint <fingerprint>`（そのマシンの trusted-keys から外し、墓石を `revoked-keys` に書く。再登録不可）。
  一覧: `backlog remote list`。失効は各マシンのファイルが正本で、relay の allowed_signers は到達性の絞り込みにすぎない。
- 登録後、回答の公開鍵の行は `trusted-keys` に `SHA256:... namespaces="harness-answer-v1@yukineko" <type> <base64>` の形で入る。

### 4.5 Ask を relay へ出せる形で park する

relay に出るのは **選択肢（options）つきで park された ask** だけ（`sync.rs` の doc: options と question_fp を持つ open な ask）。
`backlog ask park` は `--options-file` で選択肢を渡す:

```
backlog ask park --task <TASK> --question-file q.txt --options-file options.json
```

`options.json` は `[{"label": "...", "description": "..."}]`。質問文と選択肢から `question_fp` が計算されて保存される。

### 4.6 sync を定期実行

```
backlog remote sync --relay https://relay.example.com
```

自前 CA の場合のみ `--relay-ca /path/to/ca.pem`。http は loopback のみ許可され、非 loopback の平文 http は
`--allow-insecure-http` を付けない限り拒否される（**公開 IP では使わない**）。

cron の例（**未検証**）:

```
*/2 * * * * backlog remote sync --relay https://relay.example.com >> ~/.harness/remote/sync.log 2>&1
```

launchd の例（macOS。**未検証**）: `~/Library/LaunchAgents/jp.example.harness-sync.plist` で
`ProgramArguments` に `backlog remote sync --relay https://relay.example.com`、`StartInterval` に `120` を指定する。

間隔は status の stale 判定（既定 900 秒）より十分短くする。sync は別プロセスなので、遅延・失敗してもローカルの driver のサイクルは遅れない。

#### 終了コードの意味

sync は**制限側**で終了コード非 0 を返す（コード確認済み）。

- 非 0 + `unreachable: ...; not published: <id> (retained in the outbox)` — relay に届かない。publish は outbox に残り次回再送される。
  「回答は無い」とは読まない（取得できなかっただけ）。
- 非 0 + `rejected <name>: ...` — 取得した回答をマシンが拒否した。初回は `~/.harness/remote/quarantine/` に控えを残して sync を失敗させる。
  同じバイト列の再拒否は stderr に出るが sync は再度は失敗させない。拒否された回答は毎回再試行される（鍵を登録すれば通るようになりうる）。
- 非 0 + `fetch failed` / ローカル記録が読めない — 判定不能は制限側。
- 0 — publish と取得の両方が完了し、拒否が無かった。

非 0 を cron が握りつぶしていないか、ログを定期的に見ること。

## 5. 人間側（別の PC）

回答鍵（秘密鍵）を持つ PC で実行する。引数はコード確認済み。

```
backlog remote asks --relay https://relay.example.com --answer-key ~/.ssh/harness-answer --principal human
backlog remote answer --relay https://relay.example.com --answer-key ~/.ssh/harness-answer --principal human \
    --machine laptop-a --ask <ASK_ID> --label "<選択肢ラベルを asks の表示どおりに>" [--ttl-secs 14400]
```

- `--principal` は relay の allowed_signers で回答鍵に付けた principal（上の例では `human`）。
- `--label` は `asks` が一覧表示した選択肢のラベルと**完全一致**でなければならない。
- `--ttl-secs` は回答の有効期間（1〜86400、既定 14400 = 4 時間）。期限が切れると、マシンは受理しない（人間が再署名する）。
- `asks` は relay が返した `question_fp` を手元で再計算し、一致しなければ `FP MISMATCH` を出して終了コード非 0 にする
  （relay が質問文や選択肢を書き換えた可能性の検出。**この ask には答えない**）。
- relay の `submit_answer` は同じ ask への再回答で保存済みの回答を置き換える（spec §12）。

回答は次にそのマシンが `backlog remote sync` を走らせたときに取得・検証・適用される。人間が答えてから反映までの遅れは sync の間隔分。

### status の確認（MCP の `get_status`）

relay は `POST /mcp` で MCP のツール `list_asks` / `get_status` / `submit_answer` を提供する（コード確認済み）。
`get_status` は各マシンの read-only な鏡で、同期が止まった・まだ一度も同期していないマシンは
`state: "unknown"`（`snapshot: null`、`stale: true`）で返り、0 件や空配列にはならない。stale の閾値は `--status-stale-secs`（既定 900 秒）。
人間の回答鍵で署名した MCP リクエストが必要で、素の MCP クライアントから直接つなげるかは**未検証**
（本ガイドの範囲では `backlog remote asks` / `answer` を使う。スマホ署名器は未実装。spec §12）。

## 6. トラブルシュート

| 症状 | 原因の候補 | 確認・対処 |
|---|---|---|
| sync が `unreachable: ...` で非 0 | relay・プロキシ停止、DNS、ファイアウォール、TLS 証明書不正（curl が検証失敗） | VPS 側で relay とプロキシが起動しているか、証明書が有効かを確認。自前 CA なら `--relay-ca`。publish は outbox に残り再送される |
| 全リクエストが拒否される | マシンの時計ずれ（±300 秒窓）、nonce 重複、署名不正、machine-id と allowed_signers の principal の不一致 | NTP を確認。machine-id と principal を照合。`machine-key` の公開鍵が allowed_signers の行と一致するか |
| relay が起動しない | allowed_signers の行が不正（namespaces が 0 個・2 個以上・未知、principal が単一 id でない） | 起動時の標準エラーに `allowed-signers: line N: ...` が出る。書式は 3.3 |
| `backlog remote asks` が `FP MISMATCH` | relay が返した question_fp と、手元で再計算した値が違う（改竄か保存不整合） | **答えない**。マシン側の `~/.backlog/asks/` の記録と relay の `outbox-published/<machine>/<ask-id>.json` を突き合わせる |
| sync が `rejected <name>` / `quarantine/` にファイルが出る | trusted-keys に無い鍵・期限切れ・fp 不一致・ラベル不一致・nonce 使用済み・target-machine 違い・既に answered | `quarantine/` のファイルと stderr の理由（逐語）を確認。鍵なら `backlog remote enroll`。期限切れなら人間が再回答（再署名）。拒否は毎回再試行される |
| 同じ ask に再回答したのに前の回答のまま | 置き換えられた古い回答がマシン側で先に適用済み / または古い回答が残って sync が非 0 のまま | マシンが先に古い回答を適用していれば、新しい回答は「superseded」と 1 回報告されて relay から削除され、適用済みの回答が残る（spec §12 ACK）。変えたい場合は手元で別途対応する |
| `get_status` が `unknown` | そのマシンの sync が止まっている・一度も走っていない・stale 閾値超過 | そのマシンの cron / launchd と sync のログを確認。relay の時計が逆行すると stale 判定が延びる既知の穴がある（下記） |
| `asks` に ask が出ない | options 無しで park した / ask が open でない / sync が未実行 | `backlog ask park --options-file` で選択肢を付ける。open な ask だけ publish される |

「superseded」「stale」の個別メッセージ文言は、本ガイドの著者はコードから逐語確認していない。上表は現象の記述であり、文言の完全一致は保証しない。

## 7. 既知の限界（spec §12 の後回し・未着手・未測定）

spec §12（2026-12-22 時点）から転記:

- 実装済み: 適用済み・置き換えられた回答を relay から削除する ACK（spec §12）。
- 後回し（p2）:
  - relay の時計が逆行すると stale 判定が延びる。
  - quarantine に上限が無い（容量が増え続けうる）。
  - relay への PUT が 200 を返しても、保存されたことを確認していない。
  - `remote enroll` / `revoke` の store に lock が無い（並行実行で競合しうる）。
  - `--storage presence-required` は自己申告で、測れない。
- 未着手:
  - スマホ署名器（R8 後段・U2）。
  - 他の Ask クラス（R9: 批准・push grant・forget）。現状リモートで答えられるのは park された ask だけ（spec §10 D6）。
  - VPS への実配備（U4）。この文書はその手順書の草稿であり、実配備で測るまで運用負荷は未知。
- spec §10 の未測定: 同期 `AskUserQuestion` で既にセッションが止まっているものをリモートで解く手段（U3）。
- spec D7: 第 1 段では ask の内容は平文で relay に置かれる（自分の VPS と TLS が前提。内容の暗号化は後段）。
