# hostaudit

Configuration / operations security audit for servers (over ssh), an AWS
account, and the local Claude Code settings. It checks them against a fixed
baseline and prints a fix for every violation.

- Canon (the contract): [`docs/hostaudit-baseline-v1.md`](../../docs/hostaudit-baseline-v1.md)
- Testable interface (CLI, exit codes, JSON, env seams): [`CONTRACT.md`](CONTRACT.md)

## Verdicts and exit codes

Every rule yields `clean`, `not_applicable` (observed, nothing to check — kept
separate from clean), `violation` (always carries a `fix`) or `undetermined`
(could not observe — connection failure, sudo failure, unexpected exit,
unparseable output, advisories unavailable, AWS login expired). An
undetermined check is never reported as clean.

| exit | meaning |
|---|---|
| 0 | every finding is clean / not_applicable |
| 1 | at least one violation or undetermined |
| 2 | usage error |
| 3 | refused (no selection, unknown alias, missing confirmation, …) |
| 4 | inventory undetermined (ssh config unreadable, `--from-cmd` failed, AWS login expired) |

## Usage

```sh
hostaudit inventory [--json] [--from-cmd CMD] [--aws]   # ~/.ssh/config (Include followed), CMD output, EC2
hostaudit select web1 db1                                # or: hostaudit select --all
hostaudit audit [--json]                                 # B1–B9 over ssh, selected hosts only
hostaudit local [--json]                                 # L1–L3 over the 4 Claude Code settings files
hostaudit aws [--json]                                   # A1–A7, read-only
hostaudit aws apply --finding A1:<region>:<sg>:<sgr> --confirm <sgr> [--replace-cidr <cidr>]
hostaudit daily-task --print                             # ~/.daily/config.toml stanza
```

Every run appends one row per finding to `~/.hostaudit/reports.jsonl`. Every
violation or undetermined finding also goes to overwatch's
`review_findings.jsonl`, written through overwatch's own library and stored
as `unverified`. A SessionStart hook prints one line with the latest counts;
when there is no report yet, it says the state is UNKNOWN.

Thresholds live in `~/.hostaudit/config.toml`: `ssh_connect_timeout_secs`
(default 10, clamped to 1..=60) and `osv_cache_max_age_hours` (default 24,
clamped to 1..=168).

## Read-only guarantee

- Auditing is read-only. The ssh side can only send the twelve whitelisted
  commands W1–W11 (a closed enum, `src/ssh.rs`); `sudo -n` is used only for
  `sshd -T`, `ufw status` and `nft list ruleset`. The AWS side can only issue
  the Describe/List/Get calls AW1–AW9 (a closed enum, `src/aws.rs`). No code
  path builds an arbitrary command string.
- Only hosts you `select` are ever passed to ssh. `ssh` runs with
  `BatchMode=yes` and a connect timeout, and the whole call has a time limit.
- What leaves the machine: source package names and versions to OSV, TLS
  connections to port 443 of the audited hosts, AWS API calls, and (only for
  `hostaudit deps scan`, ruling 2026-12-06) the name and version of each
  public-registry package (crates.io, npm via registry.npmjs.org, PyPI, Go
  modules) in the scanned lockfiles, sent to the OSV querybatch API. Git,
  path, private-registry, replaced and workspace-member packages are never
  sent (npm scopes overridden in `.npmrc`, every requirements*.txt pin (see below)
  and Go modules matching GOPRIVATE/GONOPROXY/GONOSUMDB included).
- `hostaudit deps scan <repo> [--json]` (folded in from the former cvewatch)
  recursively finds lockfiles (skipping node_modules, target, .git, vendor,
  .venv): Cargo.lock, package-lock.json (v2/v3; v1 is unsupported),
  pnpm-lock.yaml (parsed with a real YAML parser; `link:` deps are members only if the target (resolved from the importer dir, `..` normalised, must stay inside the lock dir) matches a positive pnpm-workspace.yaml `packages` glob and no `!` glob (`*` skips dot-segments); anything else is undetermined; they are
  workspace members, `packages:` entries are default-registry packages unless
  `.npmrc` overrides the registry), yarn.lock v1 (only entries with a public
  `resolved` URL are sent), poetry.lock, uv.lock, requirements*.txt (never sent to OSV: the pip index cannot be proven public, so every package is undetermined; only
  `==` pins) and go.mod (`require` is the version source; replaced modules
  are undetermined; go.sum is ignored). Cargo/JS/Python workspace members are
  not_applicable; any other lockfile type (Gemfile.lock, composer.lock, ...)
  is undetermined (unsupported). It checks against OSV and CISA KEV; exit 0
  clean or not_applicable, 1 violation or undetermined, 2 usage error.
  Known limit: yarn Berry lockfiles are unsupported; uv/pip index settings
  are only detected from pip.conf (project, /etc, HOME, XDG_CONFIG_HOME, macOS Application Support, PIP_CONFIG_FILE), uv.toml, pyproject.toml and env vars; an unreadable one is undetermined; any PIP_*/UV_* env var containing INDEX or FIND_LINKS also blocks sending (XDG_CONFIG_DIRS, XDG_DATA_HOME, VIRTUAL_ENV, /etc/xdg and /Library/Application Support pip.conf are read too). In requirements*.txt any option line, or an option trailing a pin, overrides the whole file (only `-e <path>` stays per-line undetermined). Symlinked lockfiles/directories are not followed and make the scan undetermined; pnpm `link:` deps are members only inside pnpm-workspace.yaml `packages` globs.
- `hostaudit deps scan-all` scans every repo path listed in
  `~/.hostaudit/deps-targets.json` (JSON array) and appends one row per repo
  to `~/.hostaudit/deps-reports.jsonl`; a missing/empty/unparsable targets
  file exits 1. `daily-task --print` includes a `deps scan-all` task, and the
  single SessionStart line ends with a `deps: V violation / U undetermined /
  C clean` segment that says UNKNOWN (no/unreadable/garbage rows) or STALE
  (any repo's newest row older than `HOSTAUDIT_DEPS_STALE_HOURS`, default 36).
- Secrets: lines containing `-----BEGIN` are dropped, runs of 40 or more
  token characters become `<redacted>`, and settings `env` values and AWS
  credentials are never written.

## Security-group remediation is manual by default

Each A1/A2 finding carries the region, the SG id and name, the attachments
(instance, Name tag, ENI), the rule (`sgr-…`), the console path
(EC2 → セキュリティグループ → `<sg>` → 「インバウンドルール」→「インバウンドルールを編集」)
and the equivalent `aws ec2 revoke-security-group-ingress` command. You
apply the fix yourself.

`hostaudit aws apply` is the single opt-in exception, and it only revokes or
replaces one ingress rule. The order is fixed: show the diff, `--dry-run`
permission check, explicit per-finding confirmation (`--confirm <sgr-id>` or
typing the id on a TTY), authorize the replacement before the revoke,
revoke, then re-audit. It refuses when `CLAUDECODE` is set (autonomous
context), when stdin is not a TTY and `--confirm` is missing, and when
closing the rule would leave no other rule in the same SG admitting tcp/22
and `--replace-cidr` was not given.

## Not covered by the test suite

The real default paths are not covered by the tests (they use fakes):
`ssh`, `aws`, the https OSV fetch (`curl -fsSL` plus `unzip -p` on the OSV
`<ecosystem>/all.zip` dump), the built-in TLS probe
(`openssl s_client` | `openssl x509 -noout -enddate`), the interactive TTY
confirmation, the overwatch review-queue append and the SessionStart line.
