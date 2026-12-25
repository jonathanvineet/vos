# VOS

**Read `VISION.md` before making architectural decisions.** It is the canonical
statement of what this project is: an operating system where AI is a core OS
component rather than an application. Every design choice should be checked
against it.

## What exists today

Phase 1: a bootable hybrid BIOS/UEFI ISO that loads a bare-metal `no_std` Rust
kernel and plays the Gotham boot splash on the framebuffer. The kernel manages
its own memory, handles the timer, keyboard and mouse, runs preemptive threads,
runs isolated programs in user mode, keeps files on a virtio disk, and shows a
desktop with windows and core apps: terminal, files, editor, task manager,
settings, calculator and clock.
An AI service turns what the user types into plans: by fixed rules, and with
`run-qemu.sh model` also by a language model on the host.

## Layout

```
kernel/src/
  main.rs      entry point + the boot sequence timeline
  limine.rs    hand-rolled Limine boot protocol structs
  splash.rs    what shows while the system starts, on its own thread
  canvas.rs    the picture in memory, blending rows, framebuffer copy
  raster.rs    coverage masks for `marks`
  art.rs       the desktop's ground
  font.rs      looks up type drawn ahead of time (kernel/art/type.bin)
  theme.rs     the palette and the themes: what a pixel looks like on the display
  settings.rs  what the user has set: checked, kept in /system/settings
  clip.rs      the clipboard: only for the program that has the keyboard
  power.rs     switching off and starting again, through ACPI
  time.rs      TSC clock, calibrated once against the PIT, and the tick
  sched.rs     threads, priorities with aging, preemption, sleep, park
  process.rs   processes: start, end, wait, kill
  object.rs    kernel objects, handles with rights, channels
  syscall.rs   system call entry and every call
  elf.rs       program loader
  files.rs     the mounted filesystem and its saver thread
  block.rs     virtio disk driver
  bridge.rs    second serial port, which leads to a model on the host
  pci.rs       finding devices
  window.rs    windows as programs hold them: contents, events, limits
  desktop.rs   window management, dock, launcher, dialogs, pointer
  desktop/plan.rs    the intent bar and the plan panel
  desktop/menu.rs    the system menu, and closing everything before leaving
  desktop/motion.rs  windows and panels that move, at 60 frames a second
  desktop/themes.rs  the list of themes
  desktop/motes.rs   points of light on the ground, and their budget
  ai.rs        checks, asks about, runs and logs what the AI service suggests
  paint.rs     clipped drawing, shadows, text, damage, the pointer overlay
  sprite.rs    icons and the emblem, drawn ahead of time
  marks.rs     small shapes, round corners and pointers
  stop.rs      the screen for when the kernel stops: no locks, no allocation
  pic.rs       interrupt controllers
  input.rs     PS/2 keyboard and mouse, decoded into an event queue
  serial.rs    COM1 debug log, the `log!` macro
  gdt.rs       segments, TSS, fault stacks
  trap.rs      IDT, exception reports, deliberate faults for tests
  io.rs        port I/O
  sync.rs      `Lock`: masks interrupts while held. `Mutex`: waits its turn
  mem/         frame allocator, page tables, heap, kernel stacks
  mathx.rs     the float helpers core doesn't provide
kernel/art/    GENERATED type, icons and emblem — see tools/gen_art.py
fs/            the filesystem, with host tests
rules/         the planner that needs no model, with host tests
abi/           numbers and types shared by the kernel and programs
user/          the program library (`vos`), and programs in src/bin/
boot/limine.conf
scripts/build-iso.sh, scripts/run-qemu.sh
tools/gen_art.py, tools/gen_emblem.py, tools/fonts/
docs/DESIGN.md, docs/UI.md
```

Every file in `user/src/bin/` becomes a program in the boot image.

`kernel/art/*.bin`, `abi/src/advance.rs` and `tools/emblem.rs` are generated — edit the
tools, not the output, and commit both.
`gen_emblem.py` needs the reference artwork in the project root.

## Build and run

```sh
./scripts/build-iso.sh        # -> build/vos.iso
./scripts/build-iso.sh fast   # about a second after a change; not for testing
./scripts/run-qemu.sh         # BIOS boot
./scripts/run-qemu.sh uefi    # UEFI boot
./scripts/run-qemu.sh model   # with a language model; ./scripts/get-model.sh first
```

Homebrew puts rustup's shims in `/opt/homebrew/opt/rustup/bin`, which is not on
the default PATH; the scripts add it themselves.

Test a boot by what it says on the serial port:

```sh
./scripts/guard.sh ./scripts/test-all.sh         # everything; run before a commit
./scripts/guard.sh ./scripts/desktop-test.sh     # after VOS_FEATURES=desktop-test build
./scripts/guard.sh ./scripts/boot-test.py --expect 'boot: sequence complete'
```

Run every build and emulator through `./scripts/guard.sh <command>`, one at a
time. The development machine has 8 GB of RAM and has crashed from swap
exhaustion. The pilot plan and design decisions are in `docs/DESIGN.md`.

## Constraints that bite

- **Kernel exceptions halt the machine.** `trap.rs` prints a register report on
  COM1 and stops. The same fault in a program only ends that program.
- **Files go through `files::with`**, which waits its turn for a `Mutex`. Never
  call it while holding a `Lock`, or from an interrupt handler.
- **The filesystem never overwrites the last two commits**, and never formats a
  disk with anything on it. After a failed flush it refuses to write until it is
  mounted again: retrying would report lost data as saved. Test changes to `fs/` on the host first:
  `cargo test --release -p vos-fs --target aarch64-apple-darwin`.
- **Never follow a user pointer.** Go through `Process::read` and `write`, which
  check it. Everything in `syscall.rs` is untrusted input.
- **Programs describe windows, the desktop draws them** (`abi/src/ui.rs`).
  `window::check` bounds the work a window can cause; the desktop trusts what
  passed it, so every new item kind needs a check and a cost there.
- **The desktop thread must never wait for a program**, or a bad one freezes the
  screen.
- **Apps get their handles from `handles` in `desktop.rs`**, in an order that
  `user/src/files.rs` repeats. An app may change `/home` and read the rest.
- **The AI service only suggests.** It holds no handle that can change anything.
  A new kind of step needs a number in `abi/src/plan.rs`, and in `ai.rs` a check,
  a description in our words, and a decision whether it only looks, changes, or
  cannot be undone. `rogue.rs` tries to get around all of this.
- **The model gets only what the rules mark `unclear`**, and its answer goes
  through `vos_rules::suggested`. `rules/src/bridge.rs` and `scripts/bridge.py`
  are the two ends of one format: change them together. Never send the contents of
  files without the user having been told.
- **Nothing is allowed unseen.** `desktop/plan.rs` offers "Run" and "Yes" only
  once all of the question has been on the screen, and ignores held keys. Presses
  are handled in the order things are painted, topmost first. Every defect found
  there has a case in `scripts/defects-test.py`.
- **Do not drop a `Handle` while holding a lock.** Closing one can wake threads
  and free memory.
- **Kernel memory that programs can cause must be bounded.** The heap has a fixed
  maximum and `mem::space` keeps that much physical memory free for it. Give any
  new object a limit, per process and overall.
- **A process's children end with it.** Only the kernel starts independent ones.
- **Anything that waits for a process must check `process::stopping`**, or that
  process cannot be killed.
- **Deleting in Files is a move to `/home/.Trash`** (`user/src/files.rs`), one folder an
  item with its old path in `.from`. Names that begin with a dot are hidden from people
  and from the AI service.
- **A model may not change the settings about itself** (`rules/src/set.rs`).
- **A new setting is a line in `abi/src/setting.rs`**, and somewhere that reads it with
  `settings::get`. Only `settings::set` changes one: it checks, tells the desktop, and saves.
- **Interrupt handlers must not allocate or block.** Data they share with other
  code goes behind `sync::Lock`, held briefly.
- **The kernel is soft-float.** It uses no vector registers, so trap entry does
  not save them.
- **Bootloader data dies early.** `mem::reclaim_bootloader` frees it. Copy
  anything you need from `limine.rs` before then.
- **Pages are never writable and executable.** Build new mappings through
  `mem::paging`.
- **Animation has 16 ms a frame, without a GPU, in an emulator.** Draw whatever moves
  once into `canvas::layer` and only copy it after that. Per-pixel work is integer,
  two pixels at a time (`canvas::mix_row`). Floats are for things drawn once. Every
  motion logs its frames: look at them after a change.
- **Nothing may move for its own sake for ever.** The desktop must be able to sleep:
  motes keep a budget and end when nobody is there.
- **A pixel in memory is light and accent, not RGB** (`theme.rs`). Only `canvas::put`
  makes colours of it. Make pixels with `theme::pixel`, and blend with `canvas`.
- **Type is proportional.** Measure with `ui::measure`; only `MONO` has cells. What the
  user is asked to allow is shown in `MONO`, where every character looks different.
- **Don't trust the PIT for elapsed time.** Its counter wraps every ~55 ms. It
  calibrates the TSC once at boot, then only drives the periodic tick. Measure
  with `time::micros`, not `time::ticks`.
