#!/usr/bin/env bash
# Repro wrapper (backlog 915d852d): runs the env-gated unittest so that
# `backlog edit --repro-test` can execute it. Exits with the test's status;
# 2 if the repo root cannot be determined.
set -u
root=$(git rev-parse --show-toplevel) || exit 2
cd "$root" || exit 2
exec env BACKLOG_REPRO=1 python3 -m unittest scripts/test_no_bak_rename_915d852d.py
