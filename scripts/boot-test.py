#!/usr/bin/env python3
"""Boot build/vos.iso headlessly and check what it says on the serial port.

  scripts/guard.sh scripts/boot-test.py --expect 'boot: sequence complete'
  scripts/guard.sh scripts/boot-test.py --uefi --shot build/boot.png --expect ...

Passes when every --expect string has appeared, in order. Fails on a timeout,
on a reset or early exit, or as soon as a panic, an exception or a FAILED line
appears that was not expected.
"""
import argparse
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
BAD = ("KERNEL PANIC", "EXCEPTION", "FAILED")


def main():
    # So that `finally` runs, and the emulator goes with us.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    ap = argparse.ArgumentParser()
    ap.add_argument("--expect", action="append", required=True)
    ap.add_argument("--send", action="append", default=[], metavar="AFTER=>CMD",
                    help="send a QEMU monitor command once AFTER has appeared")
    ap.add_argument("--uefi", action="store_true")
    ap.add_argument("--shot", help="save a PNG of the screen at the end (macOS)")
    ap.add_argument("--timeout", type=float, default=60)
    ap.add_argument("--disk", help="attach this raw image; created blank, 64 MB, if missing")
    ap.add_argument("--log-writes", metavar="FILE",
                    help="record every write and flush the disk receives")
    ap.add_argument("--cpu", help="QEMU CPU model, for example max")
    ap.add_argument("--bridge", action="store_true",
                    help="connect the second serial port to scripts/bridge.py, which must run this")
    ap.add_argument("--mem", default="256", help="guest RAM in MB")
    a = ap.parse_args()

    tmp = pathlib.Path(tempfile.mkdtemp(prefix="vos-boot-"))
    serial = tmp / "serial.log"
    serial.touch()
    cmd = ["qemu-system-x86_64", "-m", a.mem, "-accel", "tcg,tb-size=64",
           "-cdrom", str(ROOT / "build/vos.iso"), "-vga", "std",
           "-display", "none", "-no-reboot", "-monitor", "stdio",
           "-serial", f"file:{serial}"]
    if a.disk:
        if not os.path.exists(a.disk):
            with open(a.disk, "wb") as f:
                f.truncate(64 << 20)
        if a.log_writes:
            open(a.log_writes, "wb").close()
            cmd += ["-blockdev", "driver=blklogwrites,node-name=d0,log-super-update-interval=1,"
                    f"file.driver=file,file.filename={a.disk},"
                    f"log.driver=file,log.filename={a.log_writes}"]
        else:
            cmd += ["-drive", f"file={a.disk},if=none,id=d0,format=raw,cache=writeback"]
        cmd += ["-device", "virtio-blk-pci,drive=d0"]
    if a.bridge:
        cmd += ["-chardev", "socket,id=bridge,path=" + os.environ.get("VOS_BRIDGE", "build/bridge.sock"), "-device", "isa-serial,chardev=bridge,index=1"]
    if a.cpu:
        cmd += ["-cpu", a.cpu]
    if a.uefi:
        exe = pathlib.Path(shutil.which("qemu-system-x86_64")).resolve()
        fw = exe.parent.parent / "share/qemu"
        shutil.copy(fw / "edk2-i386-vars.fd", tmp / "vars.fd")
        cmd += ["-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={fw}/edk2-x86_64-code.fd",
                "-drive", f"if=pflash,format=raw,unit=1,file={tmp}/vars.fd"]

    start = time.time()
    vm = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                          stderr=subprocess.PIPE)

    def monitor(line):
        vm.stdin.write((line + "\n").encode())
        vm.stdin.flush()

    allowed = [b for b in BAD if any(b in e for e in a.expect)]
    sends = [s.split("=>", 1) for s in a.send]
    error = None
    try:
        while True:
            text = serial.read_text(errors="replace")
            bad = [b for b in BAD if b in text and b not in allowed]
            if bad:
                time.sleep(1)  # let the report finish
                error = f"unexpected {bad[0]}"
                break
            while sends and sends[0][0] in text:
                monitor(sends.pop(0)[1])
                time.sleep(0.15)
            pos, missing = 0, None
            for e in a.expect:
                i = text.find(e, pos)
                if i < 0:
                    missing = e
                    break
                pos = i + len(e)
            if missing is None:
                break
            if vm.poll() is not None:
                error = f"machine reset or exited before {missing!r}"
                break
            if time.time() - start > a.timeout:
                error = f"timed out waiting for {missing!r}"
                break
            time.sleep(0.2)
        took = time.time() - start
        if a.shot and vm.poll() is None:
            ppm = tmp / "screen.ppm"
            monitor(f"screendump {ppm}")
            time.sleep(1.5)
            subprocess.run(["sips", "-s", "format", "png", str(ppm), "--out", a.shot],
                           check=True, stdout=subprocess.DEVNULL)
    finally:
        if vm.poll() is None:
            vm.kill()
        stderr = vm.communicate()[1].decode(errors="replace").strip()
        text = serial.read_text(errors="replace")
        shutil.rmtree(tmp, ignore_errors=True)

    print(text.strip())
    if stderr:
        print("qemu:", stderr)
    print(f"{'FAIL: ' + error if error else 'PASS'} ({took:.1f}s)")
    return 1 if error else 0


if __name__ == "__main__":
    sys.exit(main())
