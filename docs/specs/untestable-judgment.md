# Spec: reversible untestable decisions are decided by the AI and recorded as D (S3 follow-up)

Goal (human, ratified): CLAUDE.md §2 (2026-12-11 revision, ruling S3) and the user's 2026-12-13
statement "ゴールは人がきめる、詳細はAIできめる". A decision that cannot be tested but is
reversible is decided by the AI, recorded as a judgment (D record), and reviewed after the fact.
Irreversible, external, or undeterminable-reversibility decisions still go to the human.
docs/STRATEGY-fde-autonomy.md:62 names the gap: "condukt の `--untestable` は今も常に escalate に
切り上げる … 可逆なら auto に落とす変更は別途". The interventions ledger has no D kind although
CLAUDE.md §2 says "介入台帳の D レコード".

Details below are AI decisions (restrictive, reversible).

## R1 interventions: kind D
- `D` is added to the kinds `interventions record --kind` accepts (crates/interventions/src/main.rs
  MANUAL_KINDS and src/store.rs KINDS).
- `interventions record --kind D` with an empty or missing `--note` is refused (non-zero exit,
  nothing written). (If the existing CLI already refuses an empty note for every kind, this holds.)
- `interventions report --json` counts D records under key `D`.

## R2 condukt policy answer: judgment path
New option `--judgment-basis <TEXT>` on `condukt policy answer`.
The judgment path applies only when ALL hold:
- `--untestable` is given, and neither `--unmeasured` nor `--conflict`;
- `--reversible high`;
- `--risk` is not `high`;
- `--judgment-basis` is non-empty after trimming;
- `--recommend` names a valid option index;
- the D record is written: condukt runs `interventions record --kind D --note <NOTE>` (looked up
  on PATH) and it exits 0. NOTE contains the question, the chosen option and the basis.
Then: exit 0, stdout JSON has `"answered":true`, `"chosen":<recommended option>`,
`"judgment":true`, and the gate-decisions journal row carries `"judgment":true` and the basis.
This holds with and without `--resolve`, and regardless of autonomy.

Otherwise the old behaviour is unchanged (without --resolve: untestable escalates/blocks, never
auto; with --resolve: reject, exit 4). In particular:
- reversible medium/low, risk high, empty basis, invalid recommend -> old behaviour;
- `interventions` missing from PATH, failing to spawn, or exiting non-zero -> old behaviour, and
  stderr says the D record could not be written (undeterminable is restrictive, §3).
- `--judgment-basis` without `--untestable` changes nothing.

## R3 docs
condukt SKILL.md (the `--untestable` paragraph), flow SKILL.md (the 測れない決定 rows) and
docs/STRATEGY-fde-autonomy.md:62 describe R2 exactly. No other wording claims untestable always
escalates.
