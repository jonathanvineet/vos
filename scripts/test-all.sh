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

# Run commands at the same time, and show what each said once it is done.
side_by_side() {
    local pids=() i=0 c
    for c in "$@"; do
        $c >"build/side-$i.txt" 2>&1 & # a command and its arguments
        pids+=($!); i=$((i + 1))
    done
    for i in "${!pids[@]}"; do
        wait "${pids[$i]}" || failed=1
        cat "build/side-$i.txt"
    done
}

build() {
    if ! VOS_FEATURES="${1:-}" ./scripts/build-iso.sh >build/build.log 2>&1; then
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

PATH="$PATH:/opt/homebrew/opt/rustup/bin"
if cargo test --release -p vos-fs -p vos-rules --target "$(rustc -vV | sed -n 's/^host: //p')" >build/test-fs.log 2>&1; then
    echo "ok    filesystem  $(grep -E 'test result: ok. [1-9]' build/test-fs.log)"
else
    echo "FAIL  filesystem"; tail -20 build/test-fs.log; failed=1
fi

fault fault-page   --expect 'EXCEPTION 14 (page fault)' --expect 'unmapped page, read'
fault fault-write  --expect 'EXCEPTION 14 (page fault)' --expect 'protection violation, write'
fault fault-double --expect 'EXCEPTION 8 (double fault)'
fault fault-stack  --expect 'EXCEPTION 8 (double fault)' --expect 'last bad address 0xffffd000'
fault stop-fault   --expect 'boot: sequence complete' --expect 'EXCEPTION 14' --shot build/stop-fault.png
fault stop-panic   --expect 'boot: sequence complete' --expect 'KERNEL PANIC' --shot build/stop-panic.png

if build user-suite; then
    rm -f build/test-disk.img
    user() { failed=0; check user --disk build/test-disk.img --timeout 400 --expect 'suite: passed' --expect 'isolation test passed'; return "$failed"; }
    # Again on a CPU with SMEP, SMAP and UMIP.
    user_max() { failed=0; check user-max --cpu max --timeout 400 --expect 'suite: passed' --expect 'isolation test passed'; return "$failed"; }
    side_by_side user user_max
else
    echo "FAIL  user (build)"; failed=1
fi

if build keeper; then
    if ./scripts/power-cut-test.sh >build/test-power.log 2>&1; then
        echo "ok    power-cut  $(tail -1 build/test-power.log)"
    else
        echo "FAIL  power-cut"; sed 's/^/      /' build/test-power.log; failed=1
    fi
else
    echo "FAIL  power-cut (build)"; failed=1
fi

if build input-log; then
    S='threads: self-test passed'
    check input --timeout 40 \
        --send "$S=>sendkey a" --send "$S=>sendkey shift-b" \
        --send "$S=>sendkey up" --send "$S=>sendkey ctrl-c" \
        --send "$S=>mouse_move 12 -7" --send "$S=>mouse_button 1" \
        --send "$S=>mouse_button 0" \
        --expect "Char('a'), down: true" --expect "Char('a'), down: false" \
        --expect "Char('B'), down: true" --expect 'key: Up, down: true' \
        --expect "Char('c'), down: true, mods: Mods { shift: false, ctrl: true" \
        --expect 'dx: 12, dy: -7' --expect 'buttons: 1' --expect 'buttons: 0'
else
    echo "FAIL  input (build)"; failed=1
fi

if build desktop-test; then
    ./scripts/desktop-test.sh || failed=1
else
    echo "FAIL  desktop (build)"; failed=1
fi

if build rogue-ai; then
    side_by_side './scripts/ai-test.sh rogue' './scripts/defects-test.py rogue'
else
    echo "FAIL  ai rogue (build)"; failed=1
fi

if VOS_SCREEN=800x600 build; then
    ./scripts/defects-test.py small || failed=1
else
    echo "FAIL  small screen (build)"; failed=1
fi

# Last, so build/vos.iso is left as the normal image.
if build ""; then
    EARLY=(--expect 'exception test passed' --expect 'self-test passed'
           --expect 'keyboard ready, mouse ready' --expect 'tick test passed'
           --expect 'threads: self-test passed')
    LATE=(--expect 'user: isolation test passed' --expect 'boot: sequence complete'
          --expect 'desktop: ready')
    rm -f build/test-disk.img
    check bios --disk build/test-disk.img "${EARLY[@]}" \
        --expect 'blank disk, formatting' "${LATE[@]}" --shot build/boot.png
    # Side by side: each has its own disk, and few enough run at once to fit.
    side_by_side ./scripts/apps-test.sh ./scripts/ai-test.sh ./scripts/bridge-test.sh ./scripts/defects-test.py
    rm -f build/test-disk.img
    check uefi --uefi "${EARLY[@]}" --expect 'IN MEMORY ONLY' "${LATE[@]}" --shot build/boot-uefi.png
else
    echo "FAIL  build"; failed=1
fi
exit "$failed"
