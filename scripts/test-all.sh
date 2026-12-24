#!/usr/bin/env bash
#
# Every boot test, one at a time. Run it through the guard:
#
#   ./scripts/guard.sh ./scripts/test-all.sh
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

mkdir -p build
failed=0

build() {
    if ! VOS_FEATURES="$1" ./scripts/build-iso.sh >build/build.log 2>&1; then
        grep -A12 -E '^error' build/build.log || tail -20 build/build.log
        return 1
    fi
    if grep -A8 '^warning' build/build.log; then
        echo "warnings are not allowed"
        return 1
    fi
}

check() {
    local name="$1"; shift
    if ./scripts/boot-test.py "$@" >"build/test-$name.log" 2>&1; then
        echo "ok    $name  $(tail -1 "build/test-$name.log")"
    else
        echo "FAIL  $name"; sed 's/^/      /' "build/test-$name.log"; failed=1
    fi
}

fault() {
    local feature="$1"; shift
    if build "$feature"; then
        check "$feature" --timeout 40 --expect 'memory:' "$@" --expect 'SYSTEM HALTED'
    else
        echo "FAIL  $feature (build)"; failed=1
    fi
}

fault fault-page   --expect 'EXCEPTION 14 (page fault)' --expect 'unmapped page, read'
fault fault-write  --expect 'EXCEPTION 14 (page fault)' --expect 'protection violation, write'
fault fault-double --expect 'EXCEPTION 8 (double fault)'
fault fault-stack  --expect 'EXCEPTION 8 (double fault)' --expect 'last bad address 0xffffd000'

# Last, so build/vos.iso is left as the normal image.
if build ""; then
    OK=(--expect 'exception test passed' --expect 'self-test passed' --expect 'boot: sequence complete')
    check bios "${OK[@]}" --shot build/boot.png
    check uefi --uefi "${OK[@]}" --shot build/boot-uefi.png
else
    echo "FAIL  build"; failed=1
fi
exit "$failed"
