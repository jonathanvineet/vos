#!/usr/bin/env bash
#
# Build vos.iso — a hybrid BIOS + UEFI bootable image.
#
#   ./scripts/build-iso.sh            release build (default)
#   ./scripts/build-iso.sh fast       about a second after a change, while working
#   ./scripts/build-iso.sh debug      debug build
#
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PROFILE="${1:-release}"
LIMINE_DIR="limine-boot"
LIMINE_BRANCH="v8.x-binary"
ISO_ROOT="build/iso_root"
ISO_OUT="build/vos.iso"
USER_TARGET="x86_64-unknown-linux-gnu"

# Homebrew installs rustup's shims outside the default PATH on macOS.
if ! command -v cargo >/dev/null 2>&1 && [ -d /opt/homebrew/opt/rustup/bin ]; then
    export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
fi

for tool in cargo xorriso; do
    command -v "$tool" >/dev/null 2>&1 || { echo "error: $tool not found" >&2; exit 1; }
done

# --- 1. bootloader --------------------------------------------------------
if [ ! -d "$LIMINE_DIR" ]; then
    echo ">> fetching limine ($LIMINE_BRANCH)"
    git clone --depth=1 --branch="$LIMINE_BRANCH" \
        https://github.com/limine-bootloader/limine.git "$LIMINE_DIR"
fi
[ -x "$LIMINE_DIR/limine" ] || make -C "$LIMINE_DIR"

# --- 2. kernel ------------------------------------------------------------
echo ">> building kernel ($PROFILE)"
CARGO_PROFILE="$PROFILE"
[ "$PROFILE" = "debug" ] && CARGO_PROFILE="dev" # its folder is still called debug
cargo build --profile "$CARGO_PROFILE" -p vos-user --target "$USER_TARGET"
cargo build --profile "$CARGO_PROFILE" ${VOS_FEATURES:+--features "$VOS_FEATURES"}
KERNEL="target/x86_64-unknown-none/$PROFILE/vos"

# --- 3. iso tree ----------------------------------------------------------
echo ">> staging iso tree"
rm -rf "$ISO_ROOT"
mkdir -p "$ISO_ROOT/boot/limine" "$ISO_ROOT/EFI/BOOT"

cp "$KERNEL"            "$ISO_ROOT/boot/vos"
# VOS_SCREEN=800x600 asks for another screen size, for tests.
sed "s/1280x800/${VOS_SCREEN:-1280x800}/" boot/limine.conf >"$ISO_ROOT/boot/limine/limine.conf"
# Every program becomes a module the bootloader loads next to the kernel.
mkdir -p "$ISO_ROOT/boot/bin"
for src in user/src/bin/*.rs; do
    prog="$(basename "$src" .rs)"
    cp "target/$USER_TARGET/$PROFILE/$prog" "$ISO_ROOT/boot/bin/"
    printf '    module_path: boot():/boot/bin/%s\n' "$prog" >>"$ISO_ROOT/boot/limine/limine.conf"
done
cp "$LIMINE_DIR"/limine-bios.sys \
   "$LIMINE_DIR"/limine-bios-cd.bin \
   "$LIMINE_DIR"/limine-uefi-cd.bin  "$ISO_ROOT/boot/limine/"
cp "$LIMINE_DIR"/BOOTX64.EFI   "$ISO_ROOT/EFI/BOOT/"
cp "$LIMINE_DIR"/BOOTIA32.EFI  "$ISO_ROOT/EFI/BOOT/"

# --- 4. burn --------------------------------------------------------------
echo ">> mastering $ISO_OUT"
xorriso -as mkisofs -R -r -J \
    -b boot/limine/limine-bios-cd.bin \
    -no-emul-boot -boot-load-size 4 -boot-info-table \
    -hfsplus -apm-block-size 2048 \
    --efi-boot boot/limine/limine-uefi-cd.bin \
    -efi-boot-part --efi-boot-image --protective-msdos-label \
    -V VOS \
    "$ISO_ROOT" -o "$ISO_OUT" 2>/dev/null

# Stamp the BIOS stage-1 into the image's boot sectors.
"$LIMINE_DIR/limine" bios-install "$ISO_OUT" >/dev/null

echo ">> done: $ISO_OUT ($(du -h "$ISO_OUT" | cut -f1))"
