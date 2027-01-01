#!/usr/bin/env bash
# RED repro (backlog e0a88260): backlog's
#   cli_contract::claim_s_driver_active_count_drivers
# registers two drivers without pinning the load sample. `driver register` caps
# the live drivers at the parallelguard admission limit (1 under load), so on a
# loaded host the second register exits 1 and the test fails.
#
# The load is injected through PARALLELGUARD_PROC_ROOT (a fake /proc with high
# pressure), which the test's child processes inherit; no real load is needed.
# Exits 0 if the test passes, 1 if it fails, 2 if that cannot be determined.
set -u
cd "$(git rev-parse --show-toplevel)" || exit 2
cargo test -q -p backlog --test cli_contract --no-run || exit 2
root=$(mktemp -d) || exit 2
trap 'rm -r "$root"' EXIT
mkdir "$root/pressure" || exit 2
for k in cpu memory io; do
    printf 'some avg10=99.00 avg60=99.00 avg300=99.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n' >"$root/pressure/$k" || exit 2
done
printf 'MemTotal: 134217728 kB\nMemAvailable: 1048576 kB\n' >"$root/meminfo" || exit 2
out=$(PARALLELGUARD_PROC_ROOT="$root" cargo test -p backlog --test cli_contract claim_s_driver_active_count_drivers -- --exact 2>&1)
rc=$?
printf '%s\n' "$out"
if [ "$rc" -eq 0 ]; then
    case "$out" in
        *"1 passed"*) exit 0 ;;
        *) exit 2 ;;
    esac
fi
case "$out" in
    *"claim_s_driver_active_count_drivers ... FAILED"*) exit 1 ;;
    *) exit 2 ;;
esac
