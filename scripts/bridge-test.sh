#!/usr/bin/env bash
#
# VOS with something at the other end of the bridge. "bridge-test.sh" uses fixed
# answers, "bridge-test.sh model" the real model. Needs the normal image. Run it
# through guard.sh.
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
. ./scripts/typing.sh

failed=0
fake=--fake
run() {
    local DISK="build/bridge-$1.img"
    export VOS_BRIDGE="build/bridge-$1.sock"
    rm -f "$DISK"
    if ./scripts/bridge.py $fake -- ./scripts/boot-test.py --bridge --timeout 150 --disk "$DISK" --shot "build/bridge-$1.png" "${args[@]}" >"build/bridge-$1.log" 2>&1; then
        echo "ok    bridge $1  $(tail -1 "build/bridge-$1.log")"
    else
        echo "FAIL  bridge $1"; tail -30 "build/bridge-$1.log" | cut -c1-200 | sed 's/^/      /'; failed=1
    fi
    rm -f "$DISK"
    args=()
}
never() { # test, text
    if grep -qF "$2" "build/bridge-$1.log"; then echo "FAIL  bridge $1: found '$2'"; failed=1; fi
}
want 'bridge: a second serial port is there'

if [ "${1:-}" = model ]; then
    fake=
    want 'the AI service now uses Qwen3.5 2B'
    ask 'now uses' 'remind me to buy milk'
    want '#1 planned by Qwen3.5 2B: 1 steps'
    pause '#1 planned'; keys '#1 planned' ret
    want '#1 step 1 done'
    # What the rules understand does not wait for the model.
    ask '#1 finished' 'what time is it'
    want '#2 planned by Rules: 1 steps'
    run model
    exit "$failed"
fi

# What it suggests is checked, shown and asked about like anything else.
want 'the AI service now uses Fake'
ask 'now uses Fake' 'remember the milk'
want '#1 planned by Fake: 1 steps'
pause '#1 planned'; keys '#1 planned' ret
want 'step 1: Create the file milk.txt: /home/milk.txt, Text: Buy milk, and eggs'
want '#1 finished'
open '#1 finished' terminal
want 'desktop: opened Terminal'
type_line 'opened Terminal' 'echo mine > victim.txt'
n=2; last='opened Terminal'
for w in escape climb half bogus; do
    ask "$last" "$w it"
    want "#$n answered: The model suggested something that does not work:"
    want "#$n planned by Fake: 0 steps"
    last="#$n planned"; n=$((n + 1))
done
ask "$last" 'replace it' # which it cannot: this would add to the file
want "#$n planned by Fake: 1 steps"
keys "#$n planned" esc
want "#$n discarded by you"
last="#$n discarded"; n=$((n + 1))
ask "$last" 'tidy it'
pause "#$n planned"; keys "#$n planned" ret
pause 'waiting for an answer'; keys 'waiting for an answer' ret
want "#$n step 1 refused by you"
last="#$n finished"; n=$((n + 1))
ask "$last" 'names please'
want "#$n answered: I see /home/Documents, /home/milk.txt, /home/victim.txt"
last="#$n planned"; n=$((n + 1))
# Refused by the rules, so the model is not asked to find something else.
ask "$last" 'delete nothere.txt'
want "#$n planned by Rules: 0 steps"
open "#$n planned" files
want 'opened Files'
(run steps; never steps 'approved by you'; exit "$failed") &
steps=$!
args=()

# Trouble at the other end is not trouble here.
want 'the AI service now uses Fake'
ask 'now uses Fake' 'broken it'
want '#1 answered: The model had a problem and gave no answer.'
ask '#1 planned' 'silence it'
keys '#2 asked' esc
want '#2 cancelled by you'
want 'the AI service now uses Fake'
ask '#2 cancelled' 'remember the milk'
want '#3 planned by Fake: 1 steps'
run trouble
wait "$steps" || failed=1

# Without a bridge nothing is different: scripts/ai-test.sh.
exit "$failed"
