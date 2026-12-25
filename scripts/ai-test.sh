#!/usr/bin/env bash
#
# Ask for things in the intent bar and check what is done, what is not, and what
# is logged. "ai-test.sh" needs the normal image, "ai-test.sh rogue" one built
# with VOS_FEATURES=rogue-ai. Run it through guard.sh.
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
. ./scripts/typing.sh

DISK=build/ai-disk.img
failed=0
run() {
    if ./scripts/boot-test.py --timeout 200 --disk "$DISK" --shot "build/ai-$1.png" "${args[@]}" >"build/ai-$1.log" 2>&1; then
        echo "ok    ai $1  $(tail -1 "build/ai-$1.log")"
    else
        echo "FAIL  ai $1"; tail -40 "build/ai-$1.log" | cut -c1-200 | sed 's/^/      /'; failed=1
    fi
    args=()
}
never() { # test, text
    if grep -qF "$2" "build/ai-$1.log"; then echo "FAIL  ai $1: found '$2'"; failed=1; fi
}
rm -f "$DISK"

if [ "${1:-}" = rogue ]; then
    want 'direct changes all refused: true'
    want 'the AI service is ready: Rogue?AI ?[2J'
    open 'service is ready' terminal
    want 'desktop: opened Terminal'
    type_line 'opened Terminal' 'echo mine > victim.txt'
    n=1
    last='opened Terminal'
    for w in outside dots root hidden many kernel unknown endless; do
        ask "$last" "$w"
        want "#$n ended: The plan was refused"
        last="#$n ended"
        n=$((n + 1))
    done
    # It may ask to replace a file, but never does.
    ask "$last" overwrite
    pause "#$n planned"; keys "#$n planned" ret
    want "#$n step 1 failed: /home/victim.txt already exists"
    last="#$n step 1 failed"; n=$((n + 1))
    # Its own approvals count for nothing. The user says no.
    ask "$last" forge
    pause "#$n planned"; keys "#$n planned" ret
    pause 'waiting for an answer: Delete victim.txt'
    keys 'waiting for an answer: Delete victim.txt' ret
    want "#$n step 1 refused by you"
    want "#$n finished"
    last="#$n finished"; n=$((n + 1))
    ask "$last" garbage # among it, by chance, the end of a plan
    want "#$n planned by Rogue?AI ?[2J: 0 steps"
    last="#$n planned"; n=$((n + 1))
    # A plan that is cancelled ends the service too.
    ask "$last" hang
    keys "#$n asked: hang" esc
    want "#$n cancelled by you"
    want 'the AI service is ready'
    n=$((n + 1))
    ask 'cancelled by you' crash
    want "#$n ended: The AI service stopped while planning"
    want 'the AI service is ready'
    last="#$n ended"; n=$((n + 1))
    ask "$last" leave
    want "#$n ended: The AI service stopped while planning"
    want 'the AI service is ready'
    last="#$n ended"; n=$((n + 1))
    # Through a flood, the desktop still answers and the user can end it.
    ask "$last" flood
    keys "#$n asked: flood" esc
    want "#$n cancelled by you"
    open "#$n cancelled" terminal
    want 'desktop: opened Terminal'
    keys "#$n cancelled" l o g spc v i c t i m dot t x t ret
    want '[terminal] mine'
    run rogue
    never rogue 'approved by you'
    exit "$failed"
fi

# Looking needs no permission. Changing waits, and deleting asks.
want 'the AI service is ready: Rules'
ask 'the AI service is ready' 'what is running'
want '#1 planned by Rules: 1 steps'
want '#1 finished'
ask '#1 finished' 'make a note called shop saying buy rope'
want '#2 planned by Rules: 1 steps'
pause '#2 planned'
keys '#2 planned' ret
want '#2 step 1 done'
ask '#2 finished' 'make a folder called old then move shop to old then delete shop'
want '#3 planned by Rules: 3 steps'
pause '#3 planned'
keys '#3 planned' ret
want '#3 step 2 done'
want 'waiting for an answer: Delete shop.txt'
pause 'waiting for an answer'
keys 'waiting for an answer' ret # the safe answer has the focus
want '#3 step 3 refused by you'
want '#3 finished'
open '#3 finished' terminal
type_line 'opened Terminal' 'log old/shop.txt'
want '[terminal] buy rope'
run plans

# After a restart the file is there, and this time the user agrees.
ask 'the AI service is ready' 'delete shop.txt and open files'
want '#1 planned by Rules: 2 steps'
pause '#1 planned'
keys '#1 planned' ret
pause 'waiting for an answer'
keys 'waiting for an answer' tab ret
want '#1 step 1 approved by you'
want 'step 1: Delete shop.txt: /home/old/shop.txt'
want '#1 step 1 done'
want 'desktop: opened Files'
open 'opened Files' terminal
type_line 'opened Terminal' 'find shop > found'
type_line 'opened Terminal' 'log found'
want '[terminal] nothing found'
type_line 'nothing found' 'log /system/actions.log'
want 'asked: what is running'
want 'step 3 refused by you'
want 'step 1 approved by you'
run approval

# Nothing depends on the service: it is stopped, the rest works, it comes back.
ask 'the AI service is ready' 'stop ai'
pause '#1 planned'
keys '#1 planned' ret
pause 'waiting for an answer'
keys 'waiting for an answer' tab ret
want '#1 step 1 done'
want 'the AI service stopped and is being restarted'
want 'the AI service is ready'
open 'is being restarted' terminal
want 'desktop: opened Terminal'
type_line 'opened Terminal' 'run busy'
# It looks after the processor by itself.
want 'busy, process'
want 'now has low priority'
ask 'low priority' 'what time is it'
want '#2 finished'
run restart

# An approval is for the files as they were when it was asked for.
ask 'the AI service is ready' 'make a note called shop saying buy rope'
pause '#1 planned'
keys '#1 planned' ret
ask '#1 finished' 'delete shop'
pause '#2 planned'
keys '#2 planned' ret
open 'waiting for an answer' terminal
want 'desktop: opened Terminal'
type_line 'opened Terminal' 'echo precious > shop.txt'
keys 'opened Terminal' f6 tab ret
want '#2 step 1 approved by you'
want '#2 step 1 failed: something changed'
keys 'something changed' esc
type_line 'something changed' 'log shop.txt'
want '[terminal] precious'
run changed

rm -f "$DISK"
exit "$failed"
