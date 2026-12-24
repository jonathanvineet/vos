#!/usr/bin/env bash
#
# Cut the power while the machine is saving and check that every save it had
# confirmed is still there. Needs an image built with VOS_FEATURES=keeper. Run
# it through guard.sh.
#
# Killing the emulator alone would prove little: the host still has everything
# the guest wrote, flushed or not. So the first round records what the disk was
# sent, and fs/examples/replay.rs works out what a real disk could have lost.
# The other rounds check that the machine itself recovers.
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
PATH="$PATH:/opt/homebrew/opt/rustup/bin"

TMP="$(mktemp -d -t vos-power)"
trap 'rm -rf "$TMP"' EXIT

confirmed=0
for round in 1 2 3; do
    log=()
    if [ "$round" = 1 ]; then
        first='starting from nothing'; target=60; log=(--log-writes "$TMP/writes")
    else
        # A different moment each time. The emulator is killed right after this.
        first='intact'; target=$((confirmed + 5 + RANDOM % 60))
    fi
    if ! ./scripts/boot-test.py --disk "$TMP/disk" ${log[@]+"${log[@]}"} --timeout 60 \
        --expect "$first" --expect "saved $target;" >"$TMP/log" 2>&1; then
        cat "$TMP/log"; exit 1
    fi
    found="$(sed -nE 's/.*found ([0-9]+) intact.*/\1/p' "$TMP/log")"
    if [ "${found:-0}" -lt "$confirmed" ]; then
        echo "FAIL: $confirmed was confirmed, but only ${found:-0} was there"; exit 1
    fi
    confirmed="$(sed -nE 's/.*saved ([0-9]+);.*/\1/p' "$TMP/log" | tail -1)"
    echo "round $round: found ${found:-nothing}, killed after $confirmed"
    if [ "$round" = 1 ]; then
        cargo run --quiet --release -p vos-fs --example replay \
            --target "$(rustc -vV | sed -n 's/^host: //p')" -- "$TMP/writes" "$confirmed" 2>&1 || exit 1
    fi
done
echo PASS
