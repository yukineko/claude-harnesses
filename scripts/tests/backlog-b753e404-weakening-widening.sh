#!/usr/bin/env bash
# Repro wrapper (backlog b753e404): runs the env-gated unittest so that
# `backlog edit --repro-test` can execute it. Exits with the test's status;
# 2 if the repo root cannot be determined.
set -u
root=$(git rev-parse --show-toplevel) || exit 2
cd "$root" || exit 2
exec env BACKLOG_REPRO=1 python3 -m unittest scripts/test_weakening_matches_widening_b753e404.py
