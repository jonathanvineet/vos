#!/usr/bin/env bash
#
# Switch the machine off while it is saving, again and again, and check that
# every save it had confirmed is still there. Needs an image built with
# VOS_FEATURES=keeper. Run it through guard.sh.
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

ROUNDS="${1:-6}"
DISK="$(mktemp -t vos-disk)"; rm -f "$DISK"
trap 'rm -f "$DISK" "$DISK.log"' EXIT

confirmed=0
for round in $(seq "$ROUNDS"); do
    # A different moment each time. The emulator is killed right after this.
    target=$((confirmed + 5 + RANDOM % 25))
    if [ "$round" = 1 ]; then first='starting from nothing'; else first='intact'; fi
    if ! ./scripts/boot-test.py --disk "$DISK" --timeout 60 \
        --expect "$first" --expect "saved $target;" >"$DISK.log" 2>&1; then
        cat "$DISK.log"; exit 1
    fi
    found="$(sed -nE 's/.*found ([0-9]+) intact.*/\1/p' "$DISK.log")"
    if [ "${found:-0}" -lt "$confirmed" ]; then
        echo "FAIL: $confirmed was confirmed, but only ${found:-0} was there"; exit 1
    fi
    confirmed="$(sed -nE 's/.*saved ([0-9]+);.*/\1/p' "$DISK.log" | tail -1)"
    echo "round $round: found ${found:-nothing}, cut the power after $confirmed"
done
echo PASS
