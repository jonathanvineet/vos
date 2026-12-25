#!/usr/bin/env python3
"""Use VOS at random for a long time and see that it neither breaks nor leaks.

  VOS_FEATURES=soak scripts/guard.sh scripts/build-iso.sh
  scripts/guard.sh scripts/soak-test.py --minutes 30 --seed 1

Presses keys, moves and clicks the mouse, opens apps and asks for things. Every
few minutes it closes everything, and compares what is still in use. Fails on a
panic, a reset, a program that crashes, a desktop that stops answering, or
memory that keeps growing.
"""
import argparse
import pathlib
import random
import re
import signal
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
LINE = re.compile(r"soak: free (\d+) heap (\d+) mapped (\d+) processes (\d+) windows (\d+) files (\d+)")
NAMES = {" ": "spc", ".": "dot", "/": "slash", "-": "minus", ",": "comma", "*": "shift-8", ">": "shift-dot"}
APPS = ["terminal", "files", "editor", "monitor", "settings", "calculator", "clock", "about"]
ASKS = ["what is running", "make a note called n{} saying some words", "make a folder called d{}",
        "move n{} to d{}", "delete n{}", "delete d{}", "list home", "find n", "open n{}", "stop busy",
        "rename n{} to n{}", "copy n{} to d{}", "delete *.txt", "open the log", "help", "nonsense {}", "use the joker theme", "turn on the night light", "what is {}*3"]
COMMANDS = ["ls", "ps", "help", "run busy", "run about", "echo hello > n{}.txt", "cat n{}.txt", "find n",
            "mkdir d{}", "rm n{}.txt", "cd d{}", "cd", "free", "cp n{}.txt m{}.txt", "edit n{}.txt", "clear"]
KEYS = ["a", "b", "x", "spc", "ret", "ret", "tab", "tab", "shift-tab", "esc", "up", "down", "left", "right", "home", "end",
        "pgup", "pgdn", "backspace", "delete", "f2", "f6", "alt-tab", "alt-shift-tab", "alt-f4", "alt-f7", "alt-f8",
        "alt-up", "alt-down", "alt-left", "alt-right", "ctrl-esc", "ctrl-spc", "ctrl-c", "ctrl-s", "ctrl-z", "ctrl-n",
        "ctrl-w", "ctrl-k", "ctrl-a", "ctrl-v", "ctrl-x", "ctrl-y", "shift-down", "shift-right", "alt-m", "alt-s", "ctrl-shift-esc", "shift-delete", "meta_l", "caps_lock"]


class Failure(Exception):
    pass


def main():
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    ap = argparse.ArgumentParser()
    ap.add_argument("--minutes", type=float, default=30)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--quiet-every", type=float, default=3, help="minutes between comparisons")
    ap.add_argument("--log", default="build/soak.log")
    a = ap.parse_args()
    rnd = random.Random(a.seed)

    tmp = pathlib.Path(tempfile.mkdtemp(prefix="vos-soak-"))
    serial, disk = pathlib.Path(a.log).resolve(), tmp / "disk.img"
    serial.write_text("")
    with open(disk, "wb") as f:
        f.truncate(64 << 20)
    vm = subprocess.Popen(
        ["qemu-system-x86_64", "-m", "256", "-accel", "tcg,tb-size=64", "-cdrom", str(ROOT / "build/vos.iso"),
         "-vga", "std", "-display", "none", "-no-reboot", "-monitor", "stdio", "-serial", f"file:{serial}",
         "-drive", f"file={disk},if=none,id=d0,format=raw,cache=writeback", "-device", "virtio-blk-pci,drive=d0"],
        stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def text():
        return serial.read_text(errors="replace")

    def monitor(line, wait=0.05):
        try:
            vm.stdin.write((line + "\n").encode())
            vm.stdin.flush()
        except BrokenPipeError:
            raise Failure("the machine is gone")
        time.sleep(wait)

    def key(k):
        monitor(f"sendkey {k} 30", 0.06)

    def typed(s):
        for c in s:
            key(NAMES.get(c, c))
        key("ret")

    def check():
        t = text()
        for bad in ("KERNEL PANIC", "EXCEPTION", "stopped working", "panicked"):
            if bad in t:
                raise Failure(f"found '{bad}': " + t[t.index(bad) - 100:][:400])
        if vm.poll() is not None:
            raise Failure("the machine reset or exited")

    def sample():
        """The next report, which also shows that the desktop is alive."""
        n = len(LINE.findall(text()))
        end = time.time() + 30
        while time.time() < end:
            all = LINE.findall(text())
            if len(all) > n:
                return [int(v) for v in all[-1]]
            time.sleep(0.2)
            check()
        raise Failure("the desktop has not reported for 30 seconds")

    def quiet():
        """Close everything and report what is still in use."""
        monitor("mouse_button 0")
        for _ in range(40):
            # Alt+Tab brings back minimised windows. An editor asks about
            # unsaved work, and Tab moves to "Discard".
            for k in ("esc", "esc", "alt-tab", "ctrl-c", "alt-f4", "tab", "ret", "esc", "esc"):
                key(k)
            s = sample()
            if s[4] == 0 and s[3] <= 2:
                time.sleep(4)  # finished threads and unsaved files settle
                sample()
                return sample()
        raise Failure(f"windows did not close: {s}")

    def something():
        r = rnd.random()
        fill = lambda s: re.sub(r"\{\}", lambda _: str(rnd.randrange(6)), s)
        if r < 0.10:
            key("ctrl-esc")
            typed(rnd.choice(APPS))
        elif r < 0.20:
            key("ctrl-spc")
            typed(fill(rnd.choice(ASKS)))
            time.sleep(rnd.choice([0.1, 0.7]))
            for _ in range(rnd.randrange(4)):
                key(rnd.choice(["ret", "tab", "esc"]))
                time.sleep(0.5)
        elif r < 0.32:
            typed(fill(rnd.choice(COMMANDS)))
        elif r < 0.62:
            for _ in range(rnd.randrange(1, 12)):
                key(rnd.choice(KEYS))
        else:
            for _ in range(rnd.randrange(1, 6)):
                monitor(f"mouse_move {rnd.randrange(-500, 500)} {rnd.randrange(-400, 400)} {rnd.choice([0, 0, 0, 1, -1])}")
                if rnd.random() < 0.6:
                    monitor(f"mouse_button {rnd.choice([1, 1, 1, 2, 4])}")
                    if rnd.random() < 0.4:
                        monitor(f"mouse_move {rnd.randrange(-300, 300)} {rnd.randrange(-300, 300)}")
                    monitor("mouse_button 0")

    error, samples, actions = None, [], 0
    try:
        end = time.time() + 60
        while "service is ready" not in text():
            check()
            if time.time() > end:
                raise Failure("it did not start")
            time.sleep(0.5)
        stop = time.time() + a.minutes * 60
        next_quiet = time.time() + 60
        while time.time() < stop:
            something()
            actions += 1
            check()
            if time.time() >= next_quiet:
                samples.append(quiet())
                print(f"{(a.minutes * 60 - stop + time.time()) / 60:5.1f} min  {actions} actions  "
                      "free %d  heap %d  mapped %d  processes %d  windows %d  files %d" % tuple(samples[-1]), flush=True)
                next_quiet = time.time() + a.quiet_every * 60
        samples.append(quiet())
        # Compare with the middle, when every cache had filled. A file takes
        # some heap, and heap that was mapped takes frames.
        first, last = samples[len(samples) // 2 if len(samples) > 2 else 0], samples[-1]
        heap = last[1] - first[1] - 400 * max(0, last[5] - first[5])
        frames = first[0] - last[0] - (last[2] - first[2]) // 4096
        print(f"since the middle: heap {heap:+} bytes beyond files, {frames:+} frames beyond heap")
        if heap > 64 * 1024 or frames > 32:
            raise Failure("memory grew")
    except Failure as e:
        error = str(e)
        shot = tmp / "s.ppm"
        if vm.poll() is None:
            vm.stdin.write(f"screendump {shot}\n".encode())
            vm.stdin.flush()
            time.sleep(1.5)
            subprocess.run(["sips", "-s", "format", "png", str(shot), "--out", "build/soak.png"], stdout=subprocess.DEVNULL)
    finally:
        if vm.poll() is None:
            vm.kill()
        vm.wait()
        subprocess.run(["rm", "-rf", str(tmp)])
    print(f"FAIL: {error}" if error else f"PASS: {actions} random actions in {a.minutes:g} minutes, seed {a.seed}")
    return 1 if error else 0


if __name__ == "__main__":
    sys.exit(main())
