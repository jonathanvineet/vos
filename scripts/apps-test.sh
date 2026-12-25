#!/usr/bin/env bash
#
# Use the apps with keys alone, and check what is on the disk afterwards.
# Needs the normal image. Run it through guard.sh.
#
set -uo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

DISK=build/apps-disk.img
failed=0
. ./scripts/typing.sh
run() {
    if ./scripts/boot-test.py --timeout 150 --disk "$DISK" --shot "build/apps-$1.png" "${args[@]}" >"build/apps-$1.log" 2>&1; then
        echo "ok    apps $1  $(tail -1 "build/apps-$1.log")"
    else
        echo "FAIL  apps $1"; tail -40 "build/apps-$1.log" | sed 's/^/      /'; failed=1
    fi
    args=()
}
rm -f "$DISK"

# The terminal: files, a program that never stops, and a refusal.
open 'desktop: ready' terminal
want 'desktop: opened Terminal'
T='desktop: opened Terminal'
type_line "$T" 'echo first line > note.txt'
type_line "$T" 'mkdir box'
type_line "$T" 'mv note.txt box'
type_line "$T" 'ls box > list'
type_line "$T" 'log list'
want '[terminal] note.txt'
type_line '[terminal] note.txt' 'run busy'
type_line '[terminal] note.txt' 'this is not read'
keys '[terminal] note.txt' ctrl-c
type_line '[terminal] note.txt' 'ps > ps.txt'
type_line '[terminal] note.txt' 'log ps.txt'
want '[terminal] 0       System'
type_line '[terminal] 0       System' 'echo no > /system/x'
type_line '[terminal] 0       System' 'log box/note.txt'
want '[terminal] first line'
run terminal
if grep -q 'terminal\].*busy' build/apps-terminal.log; then
    echo "FAIL  apps terminal: busy was still running after Ctrl+C"; failed=1
fi

# After a restart: files makes one, the editor fills it, the terminal reads it.
open 'desktop: ready' files
want 'desktop: opened Files'
F='desktop: opened Files'
keys "$F" ctrl-n
type_line "$F" plan.txt
keys "$F" ret
want 'desktop: opened Editor'
E='desktop: opened Editor'
type_line "$E" 'buy rope'
type_line "$E" 'mistake'
keys "$E" ctrl-z ctrl-z ctrl-s ctrl-w
want 'desktop: closed Editor - plan.txt'
open 'desktop: closed Editor' terminal
want 'desktop: opened Terminal'
type_line 'desktop: opened Terminal' 'log plan.txt'
want '[terminal] buy rope'
type_line '[terminal] buy rope' 'log box/note.txt'
want '[terminal] first line'
run files

# Closing with unsaved work asks first, and the safe answer keeps it.
open 'desktop: ready' editor
want 'desktop: opened Editor'
E='desktop: opened Editor'
keys "$E" h i alt-f4 ret x alt-f4 tab tab ret
type_line "$E" 'kept.txt'
want 'desktop: closed'
open 'desktop: closed' terminal
type_line 'desktop: opened Terminal' 'log kept.txt'
want '[terminal] hix'
run editor

# The system monitor stops a program.
open 'desktop: ready' terminal
want 'desktop: opened Terminal'
open 'desktop: opened Terminal' monitor
want 'desktop: opened System monitor'
# Below the system itself and the AI service.
keys 'desktop: opened System monitor' up down down delete tab ret
want 'desktop: closed Terminal'
run monitor

rm -f "$DISK"
exit "$failed"
