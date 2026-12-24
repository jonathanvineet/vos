# VOS

**Read `VISION.md` before making architectural decisions.** It is the canonical
statement of what this project is: an operating system where AI is a core OS
component rather than an application. Every design choice should be checked
against it.

## What exists today

Phase 1, step 0: a bootable hybrid BIOS/UEFI ISO that loads a bare-metal
`no_std` Rust kernel and plays the Gotham boot splash on the framebuffer.
Nothing else — no scheduler, no filesystem, no AI.

## Layout

```
kernel/src/
  main.rs      entry point + the boot sequence timeline
  limine.rs    hand-rolled Limine boot protocol structs
  canvas.rs    RGB backbuffer, integer blending, framebuffer blit
  raster.rs    anti-aliased polygon rasteriser -> coverage masks
  art.rs       ground, light, emblem baking
  emblem.rs    GENERATED bat outline — see tools/gen_emblem.py
  glyphs.rs    GENERATED font outlines — see tools/gen_font.py
  font.rs      the system face: bakes glyph outlines at an optical size
  theme.rs     Gotham palette — monochrome, no hue (see VISION.md)
  time.rs      TSC clock, calibrated once against the PIT
  mathx.rs     the float helpers core doesn't provide
boot/limine.conf
scripts/build-iso.sh, scripts/run-qemu.sh
tools/gen_emblem.py, tools/gen_font.py
```

`emblem.rs` and `glyphs.rs` are generated — edit the tools, not the output.
`gen_emblem.py` needs the reference artwork in the project root.

## Build and run

```sh
./scripts/build-iso.sh        # -> build/vos.iso
./scripts/run-qemu.sh         # BIOS boot
./scripts/run-qemu.sh uefi    # UEFI boot
```

Homebrew puts rustup's shims in `/opt/homebrew/opt/rustup/bin`, which is not on
the default PATH; the scripts add it themselves.

Run every build and emulator through `./scripts/guard.sh <command>`, one at a
time. The development machine has 8 GB of RAM and has crashed from swap
exhaustion. The pilot plan and design decisions are in `docs/DESIGN.md`.

## Constraints that bite

- **No IDT.** Any CPU exception is an instant triple fault, and interrupts are
  masked. Nothing may fault.
- **No allocator.** Every buffer is a `static` in `.bss`. The raster masks come
  from a bump arena in `raster.rs`.
- **No `std` float math.** `sqrt`, `exp`, `ceil` etc. live in `mathx.rs`.
  Transcendentals are banned from per-frame loops — the splash has to stay
  smooth under full CPU emulation, where a software `expf` per pixel is the
  difference between 20 fps and 2.
- **Per-pixel work is integer.** Floats are fine for timeline math, not for
  loops that run over a million pixels.
- **Type is strokes, not bitmaps.** The face is pen centre-lines swept by
  `raster::bake_strokes`, baked per optical size. Weight is a parameter. When
  editing glyphs, watch arc sweep: much past ~250 degrees and an arc closes up
  visually — two such arcs made the first `S` render as an `8`.
- **Don't trust the PIT for elapsed time.** Its counter wraps every ~55 ms and
  there is no interrupt to catch it, so a slow frame silently loses time. The
  TSC is calibrated against it once at boot and used for everything after.
