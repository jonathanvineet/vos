# VOS pilot guide

VOS is an operating system you talk to. You say what you want done, it shows
what it is going to do, and it asks before anything that cannot be undone.

This is a pilot: it runs in an emulator, not on a real computer, and the
planning is done by fixed rules, not by a language model.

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

## Find your way

| Keys | What they do |
|---|---|
| Ctrl+Space | ask for something |
| Ctrl+Esc | open an app |
| Alt+Tab | next window |
| Alt+F4 | close a window |
| Alt+Up, Alt+Down | fill the screen, or put away |
| Alt+Left, Alt+Right | fill half the screen |
| F6 | move between window, plan, intent bar and dock |
| Esc | close, or the safe answer |

Apps: **Terminal** (type `help`), **Files**, **Editor** (Ctrl+S saves, Ctrl+Z
undoes, Ctrl+K cuts a line), **System monitor**, **About VOS**.

Apps can change files in `/home` and only look at the rest.

## Things to try to break

- In the terminal, `run busy` starts a program that never stops. Everything else
  should stay quick. `/system/ai.log` shows the AI service giving it a smaller share.
- Ask it to `stop ai`. Windows and files keep working, and it comes back.
- Turn VOS off in the middle of saving. The file is afterwards the old one or the
  new one, never half of each.

## What it cannot do yet

- Run on a real computer. It has only been tested in QEMU.
- Use a language model. Requests outside the fixed rules are refused.
- Network, sound, USB, printing, more than one processor core.
- Copy and paste, or selecting text.
- Letters outside plain English ones.
- Show the time in your time zone by itself: it shows the clock it is given.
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
