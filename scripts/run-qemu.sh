#!/usr/bin/env bash
#
# Boot build/vos.iso in QEMU.
#
#   ./scripts/run-qemu.sh          BIOS
#   ./scripts/run-qemu.sh uefi     UEFI (needs edk2 firmware from the qemu formula)
#   ./scripts/run-qemu.sh model    BIOS, with a language model that runs on this
#                                  computer (fetch it first: scripts/get-model.sh)
#   ./scripts/run-qemu.sh bios -serial stdio     with more options for QEMU
#
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

[ -f build/vos.iso ] || ./scripts/build-iso.sh

# Your files live here between runs. Delete it to start again with a blank disk.
DISK="build/disk.img"
[ -f "$DISK" ] || dd if=/dev/zero of="$DISK" bs=1 count=0 seek=64m 2>/dev/null

ARGS=(-m 512 -cdrom build/vos.iso -vga std
      -drive "file=$DISK,if=none,id=d0,format=raw"
      -device virtio-blk-pci,drive=d0
      -rtc base=localtime) # VOS has no time zones yet: it shows this clock as is

if [ "${1:-bios}" = "uefi" ]; then
    FW_DIR="$(brew --prefix qemu 2>/dev/null)/share/qemu"
    [ -f "$FW_DIR/edk2-x86_64-code.fd" ] || FW_DIR=/opt/homebrew/share/qemu
    cp -f "$FW_DIR/edk2-i386-vars.fd" build/uefi-vars.fd
    ARGS+=(
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$FW_DIR/edk2-x86_64-code.fd"
        -drive "if=pflash,format=raw,unit=1,file=build/uefi-vars.fd"
    )
fi

if [ "${1:-}" = "model" ]; then
    # The second serial port leads to scripts/bridge.py, which starts VOS and the
    # model and ends both.
    ARGS+=(-chardev socket,id=bridge,path=build/bridge.sock -device isa-serial,chardev=bridge,index=1)
    exec ./scripts/bridge.py -- qemu-system-x86_64 "${ARGS[@]}" "${@:2}"
fi

exec qemu-system-x86_64 "${ARGS[@]}" "${@:2}" # anything more goes to QEMU
