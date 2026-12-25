#!/usr/bin/env python3
"""Defects that were found by trying to break the desktop, so that they stay fixed.

  scripts/guard.sh scripts/defects-test.py            the normal image
  scripts/guard.sh scripts/defects-test.py rogue      built with VOS_FEATURES=rogue-ai
  scripts/guard.sh scripts/defects-test.py small      built with VOS_SCREEN=800x600

Name single tests after that to run only those.
"""
import pathlib
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
KEYS = {"*": "shift-8", "+": "shift-equal", "=": "equal", "(": "shift-9", "%": "shift-5", " ": "spc", ".": "dot", "/": "slash", "-": "minus", ",": "comma", ">": "shift-dot"}


class Failure(Exception):
    pass


class VM:
    def __init__(self, name):
        self.log, self.disk = ROOT / f"build/defect-{name}.log", ROOT / f"build/defect-{name}.img"
        self.shot = ROOT / f"build/defect-{name}.png"
        with open(self.disk, "wb") as f:
            f.truncate(64 << 20)
        self.start()

    def restart(self):
        """Pull the plug, and start again with the same disk."""
        self.p.kill()
        self.p.wait()
        self.start()

    def start(self):
        self.log.write_text("")
        self.p = subprocess.Popen(
            ["qemu-system-x86_64", "-m", "256", "-accel", "tcg,tb-size=64", "-cdrom", str(ROOT / "build/vos.iso"),
             "-vga", "std", "-display", "none", "-no-reboot", "-monitor", "stdio", "-serial", f"file:{self.log}",
             "-drive", f"file={self.disk},if=none,id=d0,format=raw,cache=writeback", "-device", "virtio-blk-pci,drive=d0"],
            stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def text(self):
        return self.log.read_text(errors="replace")

    def monitor(self, line, wait=0.05):
        self.p.stdin.write((line + "\n").encode())
        self.p.stdin.flush()
        time.sleep(wait)

    def key(self, *keys, wait=0.12):
        for k in keys:
            self.monitor(f"sendkey {k} 30", wait)

    def type(self, text, enter=True):
        for c in text:
            self.key(KEYS.get(c, c), wait=0.09)
        if enter:
            self.key("ret")

    def want(self, text, count=1, timeout=60):
        end = time.time() + timeout
        while self.text().count(text) < count:
            if time.time() > end or self.p.poll() is not None:
                raise Failure(f"waited for '{text}'")
            time.sleep(0.05)
        time.sleep(0.3)

    def never(self, *texts):
        for t in texts:
            if t in self.text():
                raise Failure(f"found '{t}'")

    def picture(self, tag=""):
        ppm, png = self.shot.with_suffix(".ppm"), self.shot.with_name(self.shot.stem + tag + ".png")
        self.monitor(f"screendump {ppm}", 1.5)
        subprocess.run(["sips", "-s", "format", "png", str(ppm), "--out", str(png)], stdout=subprocess.DEVNULL)
        ppm.unlink(missing_ok=True)

    def click(self, x, y):
        for _ in range(14):
            self.monitor("mouse_move -100 -100")
        while x or y:
            a, b = min(x, 100), min(y, 100)
            self.monitor(f"mouse_move {a} {b}")
            x, y = x - a, y - b
        time.sleep(0.5)
        self.monitor("mouse_button 1", 0.1)
        self.monitor("mouse_button 0", 0.8)

    def open(self, app, title, count=1):
        self.key("ctrl-esc")
        self.type(app)
        self.want(f"desktop: opened {title}", count)
        time.sleep(0.5)

    def ask(self, words):
        self.key("ctrl-spc")
        self.type(words)

    def run_plan(self, n):
        self.want(f"#{n} planned")
        time.sleep(0.8)
        self.key("ret")


def note(v, n=1):
    v.ask("make a note called shop saying milk")
    v.run_plan(n)
    v.want(f"#{n} finished")


def history(v):
    """A press on the notification list does not reach the question under it."""
    note(v)
    v.ask("delete shop")
    v.run_plan(2)
    v.want("waiting for an answer")
    v.click(1108, 762)
    for x in (860, 900, 940):
        v.click(x, 640)
    v.never("approved by you", "#2 step 1 refused")


def typing(v):
    """Typing on after asking does not run the plan."""
    v.ask("make a note called shop saying milk")
    v.type("also buy some bread", enter=False)
    time.sleep(1.5)
    v.want("#1 planned")
    v.never("#1 started")


def holding(v):
    """Neither does Enter that is still down."""
    v.ask("make a note called shop saying milk")
    v.monitor("sendkey ret 4000", 5)
    v.want("#1 planned")
    v.never("#1 started", "#1 cancelled", "#1 discarded")


def wrong_file(v):
    """Files deletes what its question names, or nothing."""
    v.open("terminal", "Terminal")
    for line in ("mkdir old", "echo keep me > plan.txt", "echo junk > old/plan.txt"):
        v.type(line)
        time.sleep(0.5)
    v.open("files", "Files")
    v.key("o", wait=0.4)
    v.key("ret", wait=0.6)
    v.key("shift-delete", wait=0.8)
    v.key("alt-tab")
    v.type("mv old older")
    time.sleep(5)
    v.key("alt-tab", wait=0.8)
    v.key("tab", "ret")
    time.sleep(1.5)
    v.key("alt-tab")
    v.type("log plan.txt")
    v.want("[terminal] keep me")
    v.type("log older/plan.txt")
    v.want("[terminal] junk")


def minimised(v):
    """A press goes to the window that can be seen there."""
    v.open("files", "Files")
    v.open("terminal", "Terminal")
    v.key("alt-down", wait=1)
    v.click(725, 110)
    v.never("closed Terminal")
    v.want("focus Files - /home", 2)


def twice(v):
    """Closing twice in a hurry does not throw away unsaved work."""
    for i in range(1, 5):
        v.open("editor", "Editor", i)
        v.type("hi", enter=False)
        time.sleep(0.5)
        v.monitor("sendkey alt-f4 1\nsendkey alt-f4 1", 2)
        v.never("not responding")
        v.key("tab", "ret")
        v.want("desktop: closed *Editor", i)


def second(v):
    """The editor notices a change made in the same second as its own."""
    v.open("terminal", "Terminal")
    v.type("run hostile watch")
    time.sleep(2)
    v.ask("open doc.txt")
    v.want("opened Editor")
    time.sleep(0.8)
    v.type("a", enter=False)
    v.key("ctrl-s")
    time.sleep(1)
    v.type("b", enter=False)
    v.key("ctrl-s", wait=1)
    v.key("ret", wait=0.5)  # keep editing
    v.key("alt-tab")
    v.type("log said")
    v.want("other program saved: Ok")
    v.type("log doc.txt")
    v.want("[terminal] precious")


def long_line(v):
    """Undo on a very long line does not use up the memory."""
    v.open("terminal", "Terminal")
    v.type("run hostile long")
    time.sleep(3)
    v.type("log said")
    v.want("long line: Ok")
    v.type("edit long.txt")
    v.want("opened Editor")
    time.sleep(2)
    v.key("end")
    for _ in range(40):
        v.key("ret", "backspace", wait=0.4)
        v.never("stopped working", "panicked")


def caps(v):
    """Ctrl and a letter mean the same with Caps Lock on."""
    v.open("editor", "Editor")
    v.key("h", "ctrl-s", wait=0.5)
    v.type("caps.txt")
    time.sleep(1)
    v.key("i", "caps_lock", "ctrl-s", wait=0.8)
    v.key("caps_lock")
    v.open("terminal", "Terminal")
    v.type("log caps.txt")
    v.want("[terminal] hi")


def frames(v):
    """Thick frames count for what they paint."""
    v.open("terminal", "Terminal")
    v.type("run hostile frame")
    time.sleep(2)
    v.type("log said")
    v.want("frames refused: true true")


def launching(v):
    """A program that keeps opening apps does not take the launcher away."""
    v.open("terminal", "Terminal")
    v.type("run hostile launch")
    time.sleep(12)
    v.open("files", "Files")
    if v.text().count("About VOS did not open") > 5:
        raise Failure("too many notices")


def again(v):
    """Asking right after cancelling works."""
    for i in range(1, 7, 2):
        v.ask("make a note called shop saying milk")
        v.monitor("sendkey esc 5", 0.02)
        v.ask("what time is it")
        time.sleep(3)
    v.never("stopped while planning")


def folder(v):
    """A folder opened from a plan is the one that shows."""
    v.ask("open documents")
    v.want("focus Files - /home/Documents")


def tall(v):
    """A question that does not fit is read to its end before it can be allowed."""
    v.ask("tallmake")
    v.want("#1 planned")
    time.sleep(0.8)
    for _ in range(6):
        v.key("ret", wait=0.8)
    v.want("#1 finished")
    for n in (2, 3):
        v.ask("tall")
        v.want(f"#{n} planned")
        time.sleep(0.8)
        for _ in range(4):
            if v.text().count("waiting for an answer") < n - 1:
                v.key("ret", wait=0.9)
        v.want("waiting for an answer", n - 1)
        time.sleep(0.8)
        if n == 2:
            v.key("tab", "ret", wait=0.8)  # would have allowed it, unread
            v.never("#2 step 1 approved")
            v.want("#2 ended")
    v.picture("-1")
    v.key("ret", wait=0.8)
    v.picture("-2")
    v.key("tab", "ret", wait=0.8)
    v.want("#3 step 1 done")


def themes(v):
    """Enter belongs to the list of themes while it shows, not to the plan below."""
    v.ask("make a note called shop saying milk")
    time.sleep(1)
    v.key("alt-t")
    v.key("down", "down", "up")
    v.want("desktop: theme Detective", 2)
    v.key("ret", wait=1)
    v.want("settings: saved")
    v.want("#1 planned")
    v.never("#1 started", "#1 discarded")
    # With the mouse: a row, then somewhere else.
    v.click(1257, 14)
    v.click(1100, 230)
    v.want("desktop: theme Joker")
    v.click(1000, 500)
    v.want("settings: saved", 2)
    time.sleep(6)  # it is on the disk after a while
    v.restart()
    v.want("settings: theme is Joker")
    v.want("desktop: ready")


def settings(v):
    """What is set in one place holds everywhere, at once and after a restart."""
    v.key("alt-s")
    v.want("opened Settings")
    time.sleep(0.6)
    v.type("seconds", enter=False)
    v.key("ret")
    v.want("settings: saved")
    v.open("terminal", "Terminal")
    for line in ("set theme batcave", "set brightness 80", "set brightness 5", "set wrong 1", "settings > all"):
        v.type(line)
        time.sleep(0.5)
    v.type("log all")
    v.want("clock-seconds    on")
    v.want("brightness       80")
    v.want("settings: saved", 2)
    time.sleep(6)
    v.restart()
    v.want("settings: theme is Batcave")
    v.want("settings: brightness is 80")
    v.want("settings: clock-seconds is on")
    v.want("desktop: ready")


def leaving(v):
    """Shutting down asks about unsaved work, keeps it if told so, and saves the rest."""
    v.open("editor", "Editor")
    v.type("precious", enter=False)
    v.key("alt-m", "up", wait=0.4)
    v.key("ret", wait=0.8)
    v.key("ret", wait=0.8)  # the safe answer
    v.never("desktop: leaving")
    v.key("alt-m", "up", wait=0.4)
    v.key("ret", wait=0.8)
    v.key("tab", "ret", wait=1.5)
    v.want("desktop: leaving")
    v.key("tab", "tab", "ret", wait=0.6)  # save it
    v.type("kept.txt")
    v.want("files saved")
    end = time.time() + 15
    while v.p.poll() is None:
        if time.time() > end:
            raise Failure("the machine is still on")
        time.sleep(0.1)
    v.start()
    v.want("desktop: ready")
    v.open("terminal", "Terminal")
    v.type("log kept.txt")
    v.want("[terminal] precious")


def tasks(v):
    """The task manager lists, slows down and ends the right program."""
    v.open("terminal", "Terminal")
    v.type("run busy")
    time.sleep(1)
    v.key("ctrl-shift-esc")
    v.want("opened Task manager")
    v.type("busy", enter=False)
    time.sleep(0.5)
    v.key("delete", wait=0.6)
    v.key("tab", "ret", wait=0.8)
    v.key("esc", "alt-tab", wait=0.5)
    v.type("ps > ps.txt")
    v.type("log ps.txt")
    v.want("[terminal] 0       System")
    v.never("busy                running")
    v.never("closed Terminal")


def clipboard(v):
    """Select, copy, cut, paste, undo and redo, and from one app to another."""
    v.open("editor", "Editor")
    v.type("alpha")
    v.type("beta", enter=False)
    v.key("ctrl-a", "ctrl-c", "ctrl-end", "ctrl-v")  # alpha betaalpha beta
    v.key("shift-home", "ctrl-x", "ctrl-z", "ctrl-y")  # the last beta goes, comes, goes
    v.key("z", "ctrl-s", wait=0.4)
    v.type("clip.txt")
    time.sleep(1)
    v.open("terminal", "Terminal")
    v.type("run hostile nosy")
    v.key("ctrl-esc")
    v.type("files")  # so that the terminal is at the back
    time.sleep(4.5)
    v.key("alt-tab")
    v.type("log clip.txt")
    v.want("[terminal] alpha\n[terminal] betaalpha\n[terminal] z")
    v.type("log said")
    v.want("clipboard: Some(Denied) Some(Denied), heard 1")
    v.type("log ", enter=False)
    v.key("ctrl-v", "ret")  # what was cut
    v.type("echo clip.txt", enter=False)
    v.key("ctrl-c")


def trash(v):
    """Files: delete and undo, copy a folder, move, and empty the trash."""
    v.open("terminal", "Terminal")
    for line in ("mkdir box", "mkdir box/in", "echo deep > box/in/a.txt", "echo top > z.txt", "mkdir far"):
        v.type(line)
        time.sleep(0.4)
    v.open("files", "Files")
    v.key("z", "delete", wait=0.8)
    v.key("ctrl-z", wait=0.8)
    v.key("b", "ctrl-c", wait=0.4)
    v.key("f", "ret", "ctrl-v", wait=0.8)  # a copy of box in far
    v.key("ctrl-v", wait=0.8)  # and another
    v.key("backspace", "z", "ctrl-x", wait=0.4)
    v.key("f", "ret", "ctrl-v", wait=0.8)  # z.txt goes there
    v.key("backspace", "b", "delete", wait=0.8)
    v.picture("-1")
    v.open("terminal", "Terminal", 2)
    v.type("log far/box copy/in/a.txt".replace("box copy", "box"))
    v.want("[terminal] deep")
    v.type("log far/z.txt")
    v.want("[terminal] top")
    v.type("ls > list")
    v.type("log list")
    v.want("[terminal] far/")
    v.never("[terminal] box/", "[terminal] z.txt")
    v.key("alt-tab", wait=0.6)
    v.click(150, 206)  # the trash
    v.picture("-2")
    v.key("ctrl-a", "ret", wait=0.3)
    v.click(290, 146)  # put it back
    v.picture("-3")
    v.key("alt-tab", wait=0.5)
    v.type("log box/in/a.txt")
    v.want("[terminal] deep", 2)
    v.never("stopped working")


def sums(v):
    """The calculator and the ask bar work out the same, and the answer can be pasted."""
    v.open("calculator", "Calculator")
    v.type("12*7+16")
    v.type("/8")  # goes on with the answer
    v.key("ctrl-c")
    v.picture()
    v.open("terminal", "Terminal")
    v.type("echo ", enter=False)
    v.key("ctrl-v", wait=0.3)
    v.type(" > sum.txt")
    v.type("log sum.txt")
    v.want("[terminal] 12.5")
    v.ask("what is 15% of 80")
    v.want("15% of 80 = 12")


def words(v):
    """Settings change when they are asked for, after the plan is run."""
    v.ask("use the joker theme")
    v.want("#1 planned")
    v.never("theme=", "#1 started")
    time.sleep(0.8)
    v.key("ret")
    v.want("#1 finished")
    v.want("settings: saved")
    v.ask("restart")
    v.run_plan(2)
    v.want("waiting for an answer")
    time.sleep(1)
    v.picture()
    v.key("ret", wait=0.8)  # the safe answer
    v.never("desktop: leaving")
    v.key("alt-t", "down", "ret", wait=0.2)  # changed at the last moment
    v.ask("restart")
    v.run_plan(3)
    v.want("waiting for an answer", 2)
    time.sleep(1.2)
    v.key("tab", "ret", wait=0.5)
    v.want("power: restart, files saved")
    end = time.time() + 15
    while v.p.poll() is None:  # -no-reboot turns a restart into the end
        if time.time() > end:
            raise Failure("it did not start again")
        time.sleep(0.1)
    v.start()
    v.want("settings: theme is Red Hood")
    v.want("desktop: ready")


def timer(v):
    """The timer calls although its window is put away."""
    v.open("clock", "Clock")
    v.picture("-1")
    v.key("tab", "spc", wait=0.5)
    v.key("l", "l", wait=0.5)
    v.picture("-2")
    v.key("tab", wait=0.3)
    v.key(*["left"] * 30, wait=0.06)  # to the shortest, 10 s
    v.key("spc", wait=0.5)
    v.picture("-3")
    v.key("alt-down")
    v.want("notice from Clock", timeout=15)
    time.sleep(0.5)
    v.picture("-4")


def title(v):
    """A long title fits on a small screen."""
    v.open("terminal", "Terminal")
    v.type("run hostile title")
    v.want("opened TTTT")
    for _ in range(3):  # the list of windows, open and closed
        v.click(343, 562)
    v.open("about", "About")


NORMAL = [history, typing, holding, wrong_file, minimised, twice, second, long_line, caps, frames, launching, again, folder, themes, settings, leaving, tasks, clipboard, trash, sums, words, timer]
SETS = {"rogue": [tall], "small": [title, typing]}


def main():
    names = sys.argv[1:]
    tests = SETS[names.pop(0)] if names and names[0] in SETS else NORMAL

    boot = threading.Lock()

    def run(t):
        failed = 0
        # Booting measures time, which goes wrong if many do it at once.
        with boot:
            time.sleep(2)
        v = VM(t.__name__)
        begin = time.time()
        try:
            v.want("desktop: ready", timeout=90)
            v.want("service is ready")
            time.sleep(0.7)
            t(v)
            v.never("KERNEL PANIC", "EXCEPTION")
            print(f"ok    defect {t.__name__}  PASS ({time.time() - begin:.1f}s)", flush=True)
        except (Failure, BrokenPipeError) as e:
            failed = 1
            tail = "\n".join("      " + l[:160] for l in v.text().splitlines()[-14:])
            print(f"FAIL  defect {t.__name__}: {e}\n{tail}", flush=True)
            if v.p.poll() is None:
                v.picture()
        finally:
            v.p.kill()
            v.p.wait()
            v.disk.unlink(missing_ok=True)
        return failed

    # They have nothing in common but the image. Each takes about 110 MB.
    with ThreadPoolExecutor(4) as pool:
        return max(pool.map(run, [t for t in tests if not names or t.__name__ in names]), default=0)


if __name__ == "__main__":
    sys.exit(main())
