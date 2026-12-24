#!/usr/bin/env bash
# Run the planner benchmark (docs/benchmark.md) in a disposable GNOME session,
# the same one as scripts/test-linux-desktop.sh. Only the telemetry traces and
# result files are kept, outside the repository; the private home is removed.
#
# The scripted planner calls no model and reads no key. A live run sends the
# fixture screens to the provider, with the key from OSKV_BENCH_API_KEY. The
# key reaches only the test process: not the build, a file or the output.
set -euo pipefail
cd "$(dirname "$0")/.."
usage() {
    cat >&2 <<'EOF'
Usage: scripts/bench-linux.sh [--tasks click-one,form-4-fields,...] [--runs N] [--out DIR]
           [--variant base|finish|plan-3|plan-12|finish+plan-3|finish+plan-12|finish+plan-3+memo|bad-replies]
       OSKV_BENCH_API_KEY=... scripts/bench-linux.sh --planner live
           --provider anthropic|google|openrouter|openai --model ID [--effort low|medium|high|auto] [--yes]
EOF
    exit 2
}
# Keep the key away from cargo, build scripts and every other child.
key=${OSKV_BENCH_API_KEY:-}
unset OSKV_BENCH_API_KEY
# Every task in the repository by default.
tasks=$(cd desktop/bench/tasks && ls *.json | sed 's/\.json$//' | paste -sd, -)
runs=1 out= planner=scripted provider= model= effort=low yes= variant=base
while test $# -gt 0; do
    case "$1" in
        --tasks) tasks=${2:-}; shift 2 || usage ;;
        --runs) runs=${2:-}; shift 2 || usage ;;
        --out) out=${2:-}; shift 2 || usage ;;
        --planner) planner=${2:-}; shift 2 || usage ;;
        --provider) provider=${2:-}; shift 2 || usage ;;
        --model) model=${2:-}; shift 2 || usage ;;
        --effort) effort=${2:-}; shift 2 || usage ;;
        --variant) variant=${2:-}; shift 2 || usage ;;
        --yes) yes=1; shift ;;
        *) usage ;;
    esac
done
case "$runs" in ""|*[!0-9]*|0*) usage ;; esac
case "$tasks" in ""|*[!a-z0-9,-]*) usage ;; esac
case "$effort" in low|medium|high|auto) ;; *) usage ;; esac
case "$variant" in
    base|finish|plan-3|plan-12|finish+plan-3|finish+plan-12|finish+plan-3+memo) ;;
    bad-replies) test "$planner" = scripted || usage ;;
    *) usage ;;
esac
for task in ${tasks//,/ }; do
    test -f "desktop/bench/tasks/$task.json" || { echo "Unknown task: $task" >&2; exit 2; }
done
count=$(tr ',' '\n' <<<"$tasks" | wc -l)
case "$planner" in
    scripted)
        test -z "$provider$model" || usage
        key=
        ;;
    live)
        case "$provider" in anthropic|google|openrouter|openai) ;; *) usage ;; esac
        case "$model" in ""|*[!A-Za-z0-9._:/@~+-]*) usage ;; esac
        test -n "$key" || { echo "Set OSKV_BENCH_API_KEY for a live run." >&2; exit 2; }
        # The first baseline averaged four requests a run.
        calls=$((count * runs * 5))
        echo "A live run sends about $calls requests with fixture screens to $provider ($model, effort $effort, variant $variant)."
        if test -z "$yes"; then
            read -r -p "Continue? [y/N] " answer
            test "$answer" = y || exit 1
        fi
        ;;
    *) usage ;;
esac
# Name the build in the telemetry header, as scripts/bundle.sh does.
if test -z "${OSKV_BUILD:-}" && build=$(git rev-parse --short=12 HEAD 2>/dev/null); then
    git diff --quiet HEAD -- || build+=-dirty
    OSKV_BUILD=$build
fi
export OSKV_BUILD
out=${out:-${XDG_STATE_HOME:-$HOME/.local/state}/oskv/bench/$(date +%Y%m%d-%H%M%S)}
source scripts/fixture-session.sh
# The portal of a new private session sometimes never opens the screen stream. The
# test then stops before its first request, so only that case gets a new session.
for attempt in 1 2 3; do
    fixture_prepare
    status=0
    # The key goes through a pipe on descriptor 3. The session reads it before it
    # starts anything else and gives it to the test process alone.
    fixture_session $((90 + count * runs * 150)) "$fixture_bin" "$tasks" "$runs" "$planner" \
        "$provider" "$model" "$effort" "$variant" 3< <(printf '%s' "$key") <<'SESSION' || status=$?
key=
IFS= read -r -u 3 key || true
exec 3<&-
fixture_settings
fixture_desktop 1
fixture_consent &
OSKV_BENCH_API_KEY=$key OSKV_BENCH_TASKS="$2" OSKV_BENCH_RUNS="$3" OSKV_BENCH_PLANNER="$4" \
    OSKV_BENCH_PROVIDER="$5" OSKV_BENCH_MODEL="$6" OSKV_BENCH_EFFORT="$7" OSKV_BENCH_VARIANT="$8" \
    "$1" --ignored --exact ui::bench::run --nocapture
SESSION
    if ! test -e "$fixture_work/no-image" || test "$attempt" = 3; then break; fi
    echo "The private session gave no screen image. No request was sent. Trying again ($((attempt + 1)) of 3)." >&2
    fixture_cleanup
done
key=
kept="$fixture_work/.local/state/oskv/telemetry"
if test -d "$kept" && test -n "$(ls -A "$kept")"; then
    mkdir -p "$out"
    cp "$kept"/* "$out"/
    echo "Traces and results in $out"
fi
exit "$status"
