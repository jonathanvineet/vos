# VOS pilot guide

VOS is an operating system you talk to. You say what you want done, it shows
what it is going to do, and it asks before anything that cannot be undone.

This is a pilot: it runs in an emulator, not on a real computer. Plans are made
by fixed rules, and if you like by a small language model on your own computer.

## Start

You need QEMU, Rust and xorriso (`brew install qemu rustup xorriso`).

```sh
./scripts/build-iso.sh     # builds build/vos.iso
./scripts/run-qemu.sh      # starts it
```

Add `uefi` to the second line to start it the way newer computers do. Click in
the window to give VOS the mouse; Ctrl+Option+G gives it back to your Mac.

Your files are kept in `build/disk.img`. Delete that file to begin again.

## Ask for something

Press **Ctrl+Space**, type, press Enter. Try these:

- `make a note called plan saying buy rope`
- `add bring a lamp to plan`
- `make a folder called trips then move plan to trips`
- `delete all txt files older than 30 days`
- `what is running`
- `open terminal`
- `help`

Looking at things happens at once. Anything that changes a file waits for **Run
plan**. Deleting, and stopping a program, also ask by themselves each time, with
the exact names. The safe answer is always the one already selected.

When it does not understand, it says so and does nothing. Everything it was asked
and everything it did is in the log: ask `show the log`.

## With a language model

The fixed rules only understand sentences like those above. A model understands
more. It runs on your own computer and uses about 1.3 GB of memory while VOS runs.

```sh
brew install llama.cpp
./scripts/get-model.sh       # once: 1.3 GB, Qwen3.5 2B, Apache 2.0 licence
./scripts/run-qemu.sh model
```

The bar at the top then names the model, with a white square before it: what you
type, and the names of your files and programs, go to the program on your
computer that runs it. What is in your files does not, and nothing goes on the
network.

- `remind me to call Anna on Friday`
- `write a short poem about bats and save it`
- `why is the sky blue`

It is a small model: it makes mistakes and sometimes states things that are not
true. It can only suggest. You see every change first, as always.

## Find your way

| Keys | What they do |
|---|---|
| Ctrl+Space | ask for something |
| Ctrl+Esc | open an app |
| Alt+Tab | next window |
| Alt+T | choose a theme |
| Alt+S | settings |
| Alt+M | system menu: restart, shut down |
| Ctrl+Shift+Esc | task manager |
| Alt+F4 | close a window |
| Alt+Up, Alt+Down | fill the screen, or put away |
| Alt+Left, Alt+Right | fill half the screen |
| F6 | move between window, plan, intent bar and dock |
| Esc | close, or the safe answer |

Apps: **Terminal** (type `help`), **Files** (Delete puts things in the
trash, Ctrl+Z brings them back, Space looks inside, Shift+Delete deletes for good),
**Editor** (Ctrl+S saves, Ctrl+Z undoes, Ctrl+Y redoes, Ctrl+F finds, Ctrl+K cuts a
line), **Calculator**, **Clock** (calendar, stopwatch, timer), **Task manager**
(ends or slows down a program), **Settings** (type to search them), **About VOS**. In
the terminal, `settings` lists what can be set and `set theme joker` sets it.

Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste everywhere, also files. In the terminal,
select with the mouse and press Ctrl+C.

Switch VOS off with the emblem at the top left. It asks about unsaved work.

Apps can change files in `/home` and only look at the rest.

## Things to try to break

- In the terminal, `run busy` starts a program that never stops. Everything else
  should stay quick. `/system/ai.log` shows the AI service giving it a smaller share.
- Ask it to `stop ai`. Windows and files keep working, and it comes back.
- Turn VOS off in the middle of saving. The file is afterwards the old one or the
  new one, never half of each.

## What it cannot do yet

- Run on a real computer. It has only been tested in QEMU.
- Read what is in your files to answer a question, or remember what you asked
  before. Each request stands on its own.
- Network, sound, USB, printing, more than one processor core.
- Letters outside plain English ones.
- Show the time in your time zone by itself: it shows the clock it is given. Settings
  can shift it.
- Notice files damaged by a failing disk. The file system checks its own records,
  not the contents of files.

## When something goes wrong

If the screen says **VOS has stopped**, please note the lines at the bottom. For a
full report, start it with the log saved to a file:

```sh
./scripts/run-qemu.sh bios -serial file:build/serial.log
```

Then send `build/serial.log`, what you did just before, and the number shown in
About VOS. The log contains what you typed in the intent bar and names of files,
so read it before sending it to anyone.
