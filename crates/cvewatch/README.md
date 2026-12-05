# cvewatch

Deterministic CVE/advisory watch for Claude Code harnesses. P1 scans a
repository's `Cargo.lock` against OSV and CISA KEV. Design: `docs/DESIGN-cvewatch.md`.

## CLI

```
cvewatch scan <repo> [--json]
```

Prints a report (human text, or JSON with `--json`: `repo`, `status`, `findings[]` with
`package`, `version`, `status`, `osv_ids`, `kev`, `reason`).

### Exit codes

| code | meaning |
|---|---|
| 0 | `clean`, or `not_applicable` (no `Cargo.lock`) |
| 1 | `violation` or `undetermined` |
| 2 | usage error (no/unknown subcommand, unknown flag, missing or extra `<repo>`) |

Statuses are four-valued: `clean`, `not_applicable`, `violation`, `undetermined`. The
overall status is the worst of the findings (violation > undetermined > clean).

## Egress (what is sent where)

* OSV (`CVEWATCH_OSV_URL`, default `https://api.osv.dev`): one `POST <base>/v1/querybatch`
  with JSON body `{"queries":[{"package":{"name","ecosystem":"crates.io"},"version"}]}`,
  then `GET <base>/v1/vulns/<id>` per reported vulnerability id. Only name + exact version
  of packages whose lockfile `source` is exactly
  `registry+https://github.com/rust-lang/crates.io-index` or `sparse+https://index.crates.io/`
  leave the machine. Git, path (no `source`) and other-registry packages are never sent;
  they are `undetermined` with a reason containing "not queried".
  Note: workspace member crates have no `source`, so they are reported as `undetermined`
  ("not queried") and a scan of a workspace repo exits 1 for that reason.
* KEV (`CVEWATCH_KEV_URL`, default the CISA known-exploited-vulnerabilities JSON): a plain GET.
* The exact body of the last OSV query is written to `<home>/last-osv-query.json`.
* HTTP is done with `curl -fsSL`; the curl exit status decides, never stdout alone.

## Environment seam

| variable | meaning |
|---|---|
| `CVEWATCH_HOME` | state dir (default `$HOME/.cvewatch`; `<tmp>/cvewatch` if no `HOME`) |
| `CVEWATCH_OSV_URL` | OSV base. `https://...` = network; `file://<dir>` reads `<dir>/querybatch.json` and `<dir>/vulns/<id>.json` |
| `CVEWATCH_KEV_URL` | KEV feed. `https://...` or `file://<path>` |
| `CVEWATCH_MAX_AGE_HOURS` | cache max age, default 24, clamped to 1..=168 (an unparsable value means 1) |

Caches: `<home>/cache/osv.json` and `<home>/cache/kev.json`, each with a `fetched_at`.
`~/.cvewatch/config.toml` is not implemented.

## Fail-closed rules

* A failed fetch (curl non-zero, missing file, malformed JSON, wrong shape) is never an
  empty feed. It falls back to a cache no older than the max age; otherwise OSV-side
  findings are `undetermined` and KEV is `unknown`.
* An OSV `results` count different from the number of queries is a failed fetch of the
  whole batch (fresh cache first, else `undetermined`). A `next_page_token` makes the
  affected package `undetermined`.
* An empty KEV feed (or empty KEV cache) is an error, so `kev` is `unknown`, and it is not
  cached. A `Cargo.lock` with zero packages is `undetermined`, not `clean`.
* OSV reported an id but `vulns/<id>.json` is missing or malformed: `violation`, the id is
  kept in `osv_ids`, `kev` is `unknown` (never `no`).
* KEV is consulted only to classify CVEs OSV reported. A clean package with KEV unavailable
  is `clean` (exit 0). A vulnerable package with KEV unavailable is a `violation` with
  `kev: unknown` and a reason naming KEV.
* An unparsable or unreadable `Cargo.lock` is `undetermined`, never `not_applicable`.
* Verdicts use `harness_core::verdict::Verdict`; exit code 1 for anything not `Clean`.
* A failure to write a cache or `last-osv-query.json` is a stderr warning only (those files
  are a fallback / audit record, not verdict inputs).

## Not implemented (P2-P5)

P2 npm/PyPI/Go lockfiles, targets.toml, daily stanza, SessionStart hook; P3 digest,
`cve-auditor` agent, skill; P4 `propose` (CWE diff); P5 hostaudit feed sharing and rule
candidate routes. None of these exist yet.
