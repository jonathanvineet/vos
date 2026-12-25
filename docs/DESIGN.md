# VOS pilot design

`VISION.md` says why VOS exists. This says what the pilot is, how it is built,
and in what order. Where the two disagree, `VISION.md` wins.

## What "ready for pilot testing" means

The pilot runs in QEMU, from one ISO, under BIOS and UEFI. It is ready when all
of these pass in an automated boot test:

1. Boots to a usable desktop, with no CPU faults, in 256 MB of guest RAM.
2. A deliberate fault in a user program kills that program and nothing else.
3. Keyboard and mouse work. Windows open, move, focus and close.
4. Several processes run preemptively. A busy loop cannot freeze the desktop.
5. Files can be created, read, listed and deleted, and survive a reboot.
6. The shell and the intent bar can both do all of the above.
7. An intent becomes a visible plan. Sensitive steps wait for approval, and
   every action is logged.
8. Killing the AI service leaves the system usable, and it restarts.
9. A 30 minute soak with random input ends with no panic and no memory leak.

Not in the pilot: real-hardware support, USB, GPU drivers, multi-core, sound,
Wi-Fi, and porting existing browsers or apps. Passing in QEMU does not show
that VOS works on a physical PC.

## Rules

- **AI sets policy, the kernel enforces it.** The AI is an ordinary process
  with special capabilities. The kernel never waits for it. If it dies, the
  default policies continue.
- **Nothing on screen is pretend.** The boot log reports the real result of
  each step, and the UI names the AI backend that is actually answering.
- **Speed means time from intent to result.** Keep models resident, reuse
  processed context, and avoid cold starts.
- **Every step boots.** A step is one commit that builds without warnings and
  passes the boot test.

## Kernel

| Part | Pilot choice | Reason |
|---|---|---|
| Boot | Limine | Already working on BIOS and UEFI |
| CPU setup | Own GDT, TSS and IDT, with a separate double-fault stack | Turns silent resets into readable faults |
| Entry stubs | Naked functions | `extern "x86-interrupt"` needs nightly Rust |
| Debug output | COM1 serial | Works before and after graphics, and tests can read it |
| Physical memory | Bitmap frame allocator that can find contiguous 2 MiB runs | Simple, and model weights need huge pages |
| Virtual memory | Kernel in the higher half, one address space per process, W^X | Isolation |
| Heap | Free-list allocator behind `GlobalAlloc` | Allows `alloc` collections |
| Interrupts | Remapped PIC, PIT tick, TSC for time | Enough for one core; APIC comes with multi-core |
| Scheduler | Preemptive priority round-robin with aging | Priorities are what the AI adjusts; aging prevents starvation |
| User mode | Ring 3, `syscall`/`sysret`, static ELF programs | Standard and small |
| Handles | Unforgeable per-process handles with rights | One mechanism for files, windows and AI permissions |
| Files | One copy-on-write filesystem, on disk, or in RAM without one | Always the last save or the one before; far fewer states to get wrong than a journal |
| Disk | virtio-blk | Simple and well specified |
| Input | PS/2 keyboard and mouse | QEMU provides both |

The kernel target is soft-float, so the kernel uses no vector registers and
interrupts do not need to save them. User programs may use SSE/AVX, so context
switches must save that state once user mode exists.

## AI service

    intent -> backend -> plan (typed steps) -> permission check -> run -> log

The service is a process that can read files and list programs, and change
nothing. The checking, asking, running and logging happen in the kernel
(`kernel/src/ai.rs`), so none of it depends on the service or a model behaving.
Steps that only look run at once. A plan that changes something waits for "Run
plan", and each step that cannot be undone also asks by itself. An approval
to delete holds only while the files are as they were when it was asked for. A step that
cannot be written to `/system/actions.log` is not done.

By itself the service may do one thing: give a program that keeps the processor
busy a lower priority, and take that back. When it stops, all are equal again.

The backend interface is `complete(request) -> plan`. Pilot backends:

1. **Rules.** Built in, always available, handles a fixed set of intents.
2. **Bridge.** A second serial port to a program on the host
   (`scripts/bridge.py`) that asks a model running there. Off unless VOS is
   started with it, since it sends text out of the machine: what was typed, and
   the names of files in `/home` and of programs, never what is in a file. No
   network is involved. Only the AI service holds the port, and cannot pass it on.

The rules come first: they answer at once and never guess. Only words they cannot
make sense of go to the model. When they understood and the answer is no, such as
a file that does not exist, the model is not asked to find another one. What it
suggests is planned by the same code as what the user types, and one bad step
refuses all of them (`suggested` in `rules/`). The plan says who made it.

The service could read files and send them over the bridge if it were replaced by
a bad one. The protection is that it is part of the boot image, and that the
bridge leads to a program the user started.

On-device inference comes after the pilot. Emulated CPU timings say nothing
useful about its speed, so it needs real x86 hardware to evaluate.

Model output is untrusted input. It is parsed into typed steps, and every step
is checked against the capabilities the user granted.

## Look

One system: true black, neutral greys, white light, no hue, as in `VISION.md`.
3D models are original low-poly meshes, generated by scripts in `tools/` and
drawn by a small integer software renderer. Per-frame work must stay cheap under
emulation, so models are pre-rendered to sprites where they do not need to move
freely.

Batman names and emblems belong to DC. Fine for a private project; a public
release would need original replacements, so theme assets stay in their own
modules.

## Order of work

Each step ends in a passing boot test and a commit.

1. Test harness: headless boot, serial capture, screenshot, pass/fail
2. Serial log, GDT, TSS, IDT, exception reports
3. Memory map, frame allocator, page tables, heap
4. Timer, keyboard, mouse
5. Kernel threads and the scheduler
6. User mode, system calls, ELF loading, handles
7. virtio-blk and the filesystem
8. Compositor, windows, desktop, 3D assets
9. Shell and the core apps: terminal, files, editor, system monitor
10. AI service, policy interface, intent bar, approvals, action log
11. Soak test, fault injection, bug fixing, pilot guide

## Who does what

Agents run **one at a time**, because the development machine has 8 GB of RAM
and has crashed from swap exhaustion. All builds and emulator runs go through
`scripts/guard.sh`.

- **Kernel**: steps 2 to 7. Checks register layouts and protocols against the
  Intel SDM, the virtio spec and Limine's headers, not memory.
- **Gotham UI**: all visual work and the 3D models. Owns the look of step 8 and
  may start on assets early, since they do not depend on the kernel.
- **AI service**: step 10.
- **Tester**: reviews each step independently and tries to break it.

## Build speed

A clean build takes about 2 seconds today. Keep dependencies at zero or near
it, commit generated assets so normal builds do not regenerate them, and treat
an incremental build over 5 seconds as a bug.
