#!/bin/sh
# Backlog repro: the README's `#[ignore = "RED: ..."]` form is blocked by
# check-test-weakening. The pytest skips without BACKLOG_REPRO=1 so it does not
# turn main red; this wrapper sets it so `backlog add --repro-test` can run it.
set -e
root="$(cd "$(dirname "$0")/../../.." && pwd)"
BACKLOG_REPRO=1 exec python3 -m pytest -q "$root/scripts/test_backlog_readme_ignore_form_20261222.py"
