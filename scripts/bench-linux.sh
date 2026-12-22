#!/usr/bin/env bash
# Run the planner benchmark (docs/benchmark.md) in a disposable GNOME session,
# the same one as scripts/test-linux-desktop.sh. Only the telemetry traces and
# result files are kept, outside the repository; the private home is removed.
# The planner is scripted: no model is called and no key is read.
set -euo pipefail
cd "$(dirname "$0")/.."
usage() {
    echo "Usage: $0 [--tasks click-one,form-4-fields,delete-asks] [--runs N] [--out DIR]" >&2
    exit 2
}
tasks=click-one,form-4-fields,delete-asks
runs=1
out=
while test $# -gt 0; do
    case "$1" in
        --tasks) tasks=${2:-}; shift 2 || usage ;;
        --runs) runs=${2:-}; shift 2 || usage ;;
        --out) out=${2:-}; shift 2 || usage ;;
        *) usage ;;
    esac
done
case "$runs" in ""|*[!0-9]*|0*) usage ;; esac
case "$tasks" in ""|*[!a-z0-9,-]*) usage ;; esac
for task in ${tasks//,/ }; do
    test -f "desktop/bench/tasks/$task.json" || { echo "Unknown task: $task" >&2; exit 2; }
done
# Name the build in the telemetry header, as scripts/bundle.sh does.
if test -z "${OSKV_BUILD:-}" && build=$(git rev-parse --short=12 HEAD 2>/dev/null); then
    git diff --quiet HEAD -- || build+=-dirty
    OSKV_BUILD=$build
fi
export OSKV_BUILD
out=${out:-${XDG_STATE_HOME:-$HOME/.local/state}/oskv/bench/$(date +%Y%m%d-%H%M%S)}
count=$(tr ',' '\n' <<<"$tasks" | wc -l)
source scripts/fixture-session.sh
fixture_prepare
status=0
fixture_session $((90 + count * runs * 150)) "$fixture_bin" "$tasks" "$runs" <<'SESSION' || status=$?
fixture_settings
fixture_desktop 1
fixture_consent &
OSKV_BENCH_TASKS="$2" OSKV_BENCH_RUNS="$3" "$1" --ignored --exact ui::bench::run --nocapture
SESSION
kept="$fixture_work/.local/state/oskv/telemetry"
if test -d "$kept" && test -n "$(ls -A "$kept")"; then
    mkdir -p "$out"
    cp "$kept"/* "$out"/
    echo "Traces and results in $out"
fi
exit "$status"
