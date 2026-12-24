#!/usr/bin/env bash
#
# Run one heavy job (build, emulator, render) without taking the host down.
#
#   ./scripts/guard.sh <command> [args...]
#
# The development machine has 8 GB and has already panicked from swap
# exhaustion. This allows one guarded job at a time, refuses to start when the
# host is short of memory or disk, and kills the job (only the job) if memory
# runs out while it is running.
#
#   exit 75  refused or stopped: try again later
#
set -uo pipefail

MIN_FREE_PCT="${GUARD_MIN_FREE_PCT:-15}"   # system-wide free memory to start
STOP_FREE_PCT="${GUARD_STOP_FREE_PCT:-8}"  # below this, stop the job
MIN_DISK_GB="${GUARD_MIN_DISK_GB:-5}"      # macOS grows swap into free disk
LOCK="${TMPDIR:-/tmp}/vos-guard.lock"

[ $# -gt 0 ] || { echo "usage: guard.sh <command> [args...]" >&2; exit 64; }

# A guarded script may call another; the outer guard already covers it.
[ -z "${VOS_GUARDED:-}" ] || exec "$@"

# Elsewhere (Linux CI) there is nothing to measure this way.
[ "$(uname)" = Darwin ] || exec "$@"

free_pct() { memory_pressure -Q 2>/dev/null | awk -F': ' '/free percentage/{print $2+0}'; }
pressure() { sysctl -n kern.memorystatus_vm_pressure_level 2>/dev/null || echo 1; }
disk_gb()  { df -g "$HOME" | awk 'NR==2{print $4}'; }

if ! mkdir "$LOCK" 2>/dev/null; then
    owner="$(cat "$LOCK/pid" 2>/dev/null || true)"
    if [ -z "$owner" ] || kill -0 "$owner" 2>/dev/null; then
        echo "guard: another heavy job is running (pid ${owner:-starting})" >&2
        exit 75
    fi
    # The owner died without cleaning up.
    rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null
    mkdir "$LOCK" 2>/dev/null || { echo "guard: lost the race for the lock" >&2; exit 75; }
fi
echo $$ > "$LOCK/pid"

child=""
# The job runs in its own process group, so that stopping it also stops an
# emulator several levels down. Returns only once the whole group is gone.
stop_job() {
    [ -n "$child" ] || return 0
    kill -TERM -- "-$child" 2>/dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        kill -0 -- "-$child" 2>/dev/null || break
        sleep 0.3
    done
    kill -KILL -- "-$child" 2>/dev/null
    wait "$child" 2>/dev/null
    child=""
}
cleanup() {
    stop_job
    rm -f "$LOCK/pid"; rmdir "$LOCK" 2>/dev/null
}
trap cleanup EXIT
trap 'exit 130' INT TERM

f="$(free_pct)"; f="${f:-100}"; d="$(disk_gb)"; p="$(pressure)"
if [ "$p" -ge 4 ] || [ "$f" -lt "$MIN_FREE_PCT" ] || [ "$d" -lt "$MIN_DISK_GB" ]; then
    echo "guard: refusing to start: ${f}% memory free, ${d} GB disk free, pressure level $p" >&2
    exit 75
fi

export VOS_GUARDED=1
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
# <&0 keeps stdin, which bash would otherwise take away from a background job.
set -m
"$@" <&0 &
child=$!
set +m
peak=0
while kill -0 "$child" 2>/dev/null; do
    rss="$(ps -axo pid=,ppid=,rss= | awk -v r="$child" '
        {pp[$1]=$2; m[$1]=$3}
        END{for(q in pp){x=q; while(x>1){if(x==r){t+=m[q];break} x=pp[x]}} print int(t/1024)}')"
    [ "${rss:-0}" -gt "$peak" ] && peak="$rss"
    f="$(free_pct)"; f="${f:-100}"
    if [ "$(pressure)" -ge 4 ] || [ "$f" -lt "$STOP_FREE_PCT" ]; then
        echo "guard: host memory critical (${f}% free): stopping this job" >&2
        stop_job
        exit 75
    fi
    sleep 1
done
wait "$child"; status=$?
stop_job # anything the job left behind
echo "guard: peak ${peak} MB, host now $(free_pct)% free" >&2
exit "$status"
