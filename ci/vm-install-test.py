#!/usr/bin/env python3
"""End-to-end test: boot the Celestia ISO in QEMU, drive the installer with
key presses, install onto an empty virtual disk, then boot the installed
system. Screenshots and the installation log go to the output folder.

Usage: vm-install-test.py <iso> <output-dir>
Needs: qemu-system-x86_64 with KVM, OVMF, qemu-img, ImageMagick (convert).
"""
import os
import shutil
import socket
import subprocess
import sys
import time

ISO, OUT = sys.argv[1], sys.argv[2]
os.makedirs(OUT, exist_ok=True)
WORK = os.path.abspath("vm")
os.makedirs(WORK, exist_ok=True)
DISK = f"{WORK}/disk.qcow2"
VARS = f"{WORK}/vars.fd"
MON = f"{WORK}/mon.sock"
SER = f"{WORK}/serial.sock"

for code, vars_ in [("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
                    ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd")]:
    if os.path.exists(code):
        OVMF_CODE = code
        shutil.copy(vars_, VARS)
        break
else:
    sys.exit("OVMF firmware not found")

subprocess.run(["qemu-img", "create", "-f", "qcow2", DISK, "40G"], check=True)
shot_no = 0


def log(msg):
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


def start_vm(with_iso):
    for s in (MON, SER):
        if os.path.exists(s):
            os.remove(s)
    cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-m", "6144", "-smp", "4",
           "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF_CODE}",
           "-drive", f"if=pflash,format=raw,file={VARS}",
           "-drive", f"file={DISK},if=virtio,format=qcow2",
           "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
           "-vga", "std", "-display", "none",
           "-monitor", f"unix:{MON},server=on,wait=off",
           "-serial", f"unix:{SER},server=on,wait=off"]
    if with_iso:
        cmd += ["-cdrom", ISO]
    vm = subprocess.Popen(cmd)
    for _ in range(50):
        if os.path.exists(MON) and os.path.exists(SER):
            break
        time.sleep(0.2)
    return vm


def monitor(cmd):
    with socket.socket(socket.AF_UNIX) as s:
        s.connect(MON)
        s.settimeout(2)
        try:
            s.recv(4096)
        except socket.timeout:
            pass
        s.sendall((cmd + "\n").encode())
        time.sleep(0.3)


def shot(name):
    global shot_no
    shot_no += 1
    ppm = f"{WORK}/screen.ppm"
    if os.path.exists(ppm):
        os.remove(ppm)
    monitor(f"screendump {ppm}")
    for _ in range(20):
        if os.path.exists(ppm) and os.path.getsize(ppm) > 0:
            break
        time.sleep(0.25)
    time.sleep(0.5)
    path = f"{OUT}/{shot_no:02d}-{name}.png"
    subprocess.run(["convert", ppm, path], check=False)
    log(f"screenshot {path}")


def keys(*names, pause=0.35):
    for k in names:
        monitor(f"sendkey {k}")
        time.sleep(pause)


def type_text(text):
    keys(*["spc" if c == " " else c for c in text])


class Serial:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(SER)
        self.s.settimeout(1)
        self.buf = ""

    def send(self, text):
        # The guest only drains the serial line once a program reads it:
        # never block on it.
        try:
            self.s.sendall(text.encode())
        except (socket.timeout, BlockingIOError):
            pass

    def read(self):
        try:
            data = self.s.recv(65536).decode(errors="replace")
        except socket.timeout:
            return ""
        self.buf += data
        return data

    def wait_for(self, text, timeout, poke=False):
        end = time.time() + timeout
        while time.time() < end:
            self.read()
            if text in self.buf:
                return True
            if poke:
                self.send("\n")
                time.sleep(8)
        return False

    def sh(self, cmd, timeout=60):
        """Run a shell command on the live system and return its output."""
        self.buf = ""
        self.send(f"{cmd}; echo __CEL''DONE__\n")
        if not self.wait_for("__CELDONE__", timeout):
            return None
        out = self.buf.split("__CELDONE__")[0]
        return out.split("\n", 1)[1] if "\n" in out else out


# ---------- 1. live system and installer ----------
log("booting the ISO")
vm = start_vm(with_iso=True)
ser = Serial()
time.sleep(45)
shot("live-boot")
if not ser.wait_for("nixos@", 420, poke=True):
    shot("boot-timeout")
    open(f"{OUT}/serial.txt", "w").write(ser.buf)
    sys.exit("the live system did not reach a shell on the serial console")
log("live system is up")
for _ in range(30):
    if "celestia-install" in (ser.sh("pgrep -a celestia-install") or ""):
        break
    time.sleep(3)
else:
    shot("no-installer")
    open(f"{OUT}/serial.txt", "w").write(ser.buf)
    sys.exit("the installer did not start on the first console")
time.sleep(3)
shot("installer-menu")

# Language: French (France), through the search.
keys("down", "down", "ret")
keys("slash")
type_text("fr")
shot("language-search")
keys("ret")
# Disk: erase the whole disk, first disk.
keys("down", "down", "ret")
keys("ret")
time.sleep(1)
shot("disk-list")
keys("slash")
type_text("vda")
keys("ret")
# User account.
keys("down", "down", "down", "down", "ret")
type_text("luna")
keys("ret")
type_text("Luna")
keys("ret")
type_text("celestia")
keys("ret")
type_text("celestia")
keys("ret")
time.sleep(1)
keys("down")
shot("menu-ready")
# Install, confirm.
keys("ret")
time.sleep(2)
shot("confirm")
keys("down", "ret")
log("installation started")
time.sleep(45)
shot("installing")

result = None
deadline = time.time() + 70 * 60
last_progress = 0
while time.time() < deadline:
    tail = ser.sh("tail -n 2 /tmp/celestia-install.log 2>/dev/null") or ""
    if "CELESTIA-INSTALL: OK" in tail:
        result = "ok"
        break
    if "CELESTIA-INSTALL: FAILED" in tail:
        result = "failed"
        break
    if time.time() - last_progress > 300:
        last_progress = time.time()
        log("still installing: " + tail.strip().replace("\n", " | ")[-160:])
        shot("installing")
    time.sleep(20)

full_log = ser.sh("cat /tmp/celestia-install.log", timeout=120) or ""
with open(f"{OUT}/celestia-install.log", "w") as f:
    f.write(full_log)
shot("install-finished")
if result != "ok":
    print(full_log[-6000:])
    vm.kill()
    sys.exit(f"installation result: {result or 'timeout'}")
log("installation succeeded")

ser.sh("sudo umount -R /mnt; sync", timeout=120)
ser.send("sudo poweroff\n")
try:
    vm.wait(timeout=120)
except subprocess.TimeoutExpired:
    monitor("quit")
    vm.wait(timeout=30)

# ---------- 2. installed system ----------
log("booting the installed system")
vm = start_vm(with_iso=False)
time.sleep(6)
shot("boot-menu")
time.sleep(80)
shot("first-boot")
time.sleep(130)
shot("login-screen")
alive = vm.poll() is None
monitor("quit")
try:
    vm.wait(timeout=30)
except subprocess.TimeoutExpired:
    vm.kill()
if not alive:
    sys.exit("the installed system stopped while booting")
log("done: the installed system booted (check the login-screen picture)")
