# Shared by the tests that drive VOS with keys. Source it.
# Each function adds to `args`, which boot-test.py is then run with.

args=()
want() { args+=(--expect "$1"); }
# Press keys after something has appeared in the log.
keys() { local after="$1" k; shift; for k in "$@"; do args+=(--send "$after=>sendkey $k"); done; }
# Type a line of text after something has appeared, then Enter.
type_line() {
    local after="$1" text="$2" i c
    for ((i = 0; i < ${#text}; i++)); do
        c="${text:i:1}"
        case "$c" in
            ' ') c=spc ;; '.') c=dot ;; '/') c=slash ;; '-') c=minus ;; ',') c=comma ;;
            '>') c=shift-dot ;; [A-Z]) c="shift-$(tr 'A-Z' 'a-z' <<<"$c")" ;;
        esac
        keys "$after" "$c"
    done
    keys "$after" ret
}
# Open an app by name.
open() { keys "$1" ctrl-esc; type_line "$1" "$2"; }
# Ask in the intent bar.
ask() { keys "$1" ctrl-spc; type_line "$1" "$2"; }
# Keys that do nothing, for as long as answers are not accepted yet.
pause() { keys "$1" up up up up up up; }
