#!/usr/bin/env bash
#
# Drive the desktop with keys and the mouse, and check what it says it did.
# Needs an image built with VOS_FEATURES=desktop-test. Run it through guard.sh.
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

failed=0
args=()
send() { args+=(--send "$1=>$2"); }
want() { args+=(--expect "$1"); }
# Type after something has appeared.
keys() { local after="$1" k; shift; for k in "$@"; do send "$after" "sendkey $k"; done; }

begin() {
    args=()
    keys 'boot: sequence complete' a
    keys 'desktop: ready' ctrl-esc
    # The launcher finds it by name.
    keys 'launcher open' t e s t ret
    want 'desktop: opened Test window'
}
run() {
    if ./scripts/boot-test.py --timeout 90 --shot "build/desktop-$1.png" "${args[@]}" >"build/desktop-$1.log" 2>&1; then
        echo "ok    desktop $1  $(tail -1 "build/desktop-$1.log")"
    else
        echo "FAIL  desktop $1"; sed 's/^/      /' "build/desktop-$1.log"; failed=1
    fi
}

begin # moving and sizing, with keys and then the mouse
keys 'event 6' alt-f7 right down ret
want 'Test window at 72,80 502x329'
keys 'Test window at 72,80' alt-up
want 'Test window at 0,28 1280x700'
want 'event 6 code 0 mods 0 at 1278,671'
keys '1280x700' alt-up
send 'at 1278,671' 'mouse_move -500 -308' # from the middle to the title bar
send 'at 1278,671' 'mouse_button 1'
send 'at 1278,671' 'mouse_move 100 60'
send 'at 1278,671' 'mouse_button 0'
want 'Test window at 172,140 502x329'
send 'at 172,140' 'mouse_move 433 316' # to the bottom right corner
send 'at 172,140' 'mouse_button 1'
send 'at 172,140' 'mouse_move 50 40'
send 'at 172,140' 'mouse_button 0'
want 'Test window at 172,140 552x369'
want 'event 6 code 0 mods 0 at 550,340'
send '552x369' 'mouse_move -200 -100' # inside: the program gets the click
send '552x369' 'mouse_button 1'
send '552x369' 'mouse_button 0'
want 'event 2 code 1'
want 'event 3 code 1'
keys 'event 3 code 1' alt-f4
want 'desktop: closed Test window'
run windows

begin # two windows, the switcher, keys go to the one in front, minimising
keys 'opened Test window' x
want 'event 1 code 120'
keys 'code 120' ctrl-esc a b o u t ret
want 'desktop: opened About VOS'
keys 'opened About VOS' alt-tab
want 'desktop: focus Test window'
keys 'focus Test window' z alt-down
want 'event 1 code 122'
want 'desktop: minimised Test window'
want 'desktop: focus About VOS'
keys 'focus About VOS' esc
want 'desktop: closed About VOS'
run switching

begin # a program that crashes takes nothing with it, and can be opened again
keys 'event 7 code 1' c
want 'process uitest'
want 'desktop: closed Test window'
want 'Test window stopped working'
keys 'stopped working' tab ret
want 'desktop: started Test window'
want 'desktop: opened Test window'
run crash

begin # a program that floods the desktop and never listens can still be closed
keys 'event 7 code 1' f
want 'code 102'
keys 'code 102' alt-f7 right down ret alt-f4
want 'Test window at 72,80'
# The second time counts only after a few seconds.
for _ in $(seq 40); do keys 'Test window at 72,80' alt-f4; done
want 'was not responding'
want 'desktop: closed Test window'
run flood

exit "$failed"
