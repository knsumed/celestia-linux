#!/usr/bin/env python3
"""End-to-end test: boot the Celestia ISO in QEMU, drive the installer with
key presses, install onto an empty virtual disk, then boot the installed
system. Screenshots and the installation log go to the output folder.

Usage: vm-install-test.py <iso> <output-dir>
Needs: qemu-system-x86_64 with KVM, OVMF, qemu-img, ImageMagick (convert).
"""
import os
import re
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
    names = []
    for c in text:
        if c == " ":
            names.append("spc")
        elif c.isupper():
            names.append("shift-" + c.lower())
        else:
            names.append(c)
    keys(*names)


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
        text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07", "", self.buf).replace("\r", "")
        out = text.split("__CELDONE__")[0]
        # Drop the echo of the command itself (it holds the quoted marker).
        if "__CEL''DONE__" in out:
            out = out.split("__CEL''DONE__", 1)[1].split("\n", 1)[-1]
        return out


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
    if "INSTALLER-RUNNING" in (ser.sh("pgrep -x celestia-instal >/dev/null && echo INSTALLER-RUNNING") or ""):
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

# Test-only: a login prompt on the serial port of the installed system,
# added through custom.nix (which also checks that custom.nix is honoured).
import base64
custom = """{ ... }:
{
  boot.kernelParams = [ "console=tty0" "console=ttyS0,115200" ];
  systemd.services."serial-getty@ttyS0" = { enable = true; wantedBy = [ "getty.target" ]; };
}
"""
b64 = base64.b64encode(custom.encode()).decode()
ser.sh(f"echo {b64} | base64 -d | sudo tee /mnt/etc/celestia/custom.nix >/dev/null")
out = ser.sh("sudo nixos-install --root /mnt --flake /mnt/etc/celestia#celestia --no-root-passwd --no-channel-copy "
             "> /tmp/reinstall.log 2>&1; echo rc=$?", timeout=1800) or ""
if "rc=0" not in out:
    print(ser.sh("tail -n 40 /tmp/reinstall.log", timeout=60))
    sys.exit("could not add the test login prompt to the installed system")
ser.sh("sudo rm -f /mnt/etc/resolv.conf")  # as the installer does after nixos-enter
log("test login prompt added")

ser.sh("sudo umount -R /mnt; sync", timeout=120)
ser.send("sudo poweroff\n")
try:
    vm.wait(timeout=120)
except subprocess.TimeoutExpired:
    monitor("quit")
    vm.wait(timeout=30)

# ---------- 2. installed system ----------
results = []


def check(name, ok, detail=""):
    results.append((name, ok, detail))
    log(("PASS " if ok else "FAIL ") + name + (f": {detail}" if detail and not ok else ""))


log("booting the installed system")
vm = start_vm(with_iso=False)
time.sleep(6)
shot("boot-menu")
ser = Serial()
if not ser.wait_for("login:", 420, poke=True):
    shot("no-login-prompt")
    open(f"{OUT}/serial.txt", "w").write(ser.buf)
    sys.exit("the installed system did not show a login prompt")
check("installed system boots to a login prompt", True)
time.sleep(30)
shot("login-screen")

# Serial login as the user created in the installer.
ser.buf = ""
ser.send("luna\n")
ser.wait_for("assword", 30)
ser.send("celestia\n")
check("user account from the installer can log in", ser.wait_for("luna@celestia", 60), ser.buf[-300:])
PW = "echo celestia | sudo -S -p ''"

# The desktop: type the password on the login screen.
dm = ser.sh("systemctl is-active display-manager") or ""
check("login screen service is running", "active" in dm.split(), dm.strip())
keys(*list("celestia"))
keys("ret")
time.sleep(90)
shot("desktop")
sessions = ser.sh("for s in $(loginctl list-sessions --no-legend | awk '{print $1}'); do "
                  "loginctl show-session $s -p Name -p Type -p Seat --value | paste -sd' '; done") or ""
graphical = any(l.startswith("luna ") and ("wayland" in l or "x11" in l) for l in sessions.splitlines())
check("desktop session opens after typing the password", graphical, sessions.strip())
if not graphical:
    ser.sh(f"journalctl -b -u display-manager --no-pager | tail -n 80 > /tmp/dm.log; {PW} true")
    open(f"{OUT}/display-manager.log", "w").write(ser.sh("cat /tmp/dm.log", timeout=60) or "")

os_release = ser.sh("grep ^NAME= /etc/os-release") or ""
check("user's full name was saved", "Luna" in (ser.sh("getent passwd luna | cut -d: -f5") or ""))
check("os-release says Celestia Linux", 'NAME="Celestia Linux"' in os_release or "NAME=Celestia Linux" in os_release, os_release.strip())
out = ser.sh("fastfetch --pipe 2>&1 | head -n 18") or ""
open(f"{OUT}/fastfetch.txt", "w").write(out)
check("fastfetch shows Celestia Linux and its logo", "Celestia Linux" in out and "=========" in out, out.strip())
time.sleep(60)  # let services that retry settle
failed = (ser.sh("systemctl --failed --no-legend --plain | awk '{print $1}' | paste -sd' '") or "").strip()
check("no failed system services", failed == "", failed)
if failed:
    logs = ser.sh(f"for u in {failed}; do echo \"== $u\"; journalctl -b -u $u --no-pager | tail -n 25; done", timeout=60) or ""
    open(f"{OUT}/failed-units.log", "w").write(logs)


def flake(args, timeout=1200):
    out = ser.sh(f"{PW} flake {args} > /tmp/flake.out 2>&1; echo rc=$?; tail -n 6 /tmp/flake.out", timeout=timeout) or ""
    with open(f"{OUT}/flake-commands.txt", "a") as f:
        f.write(f"$ sudo flake {args}\n{out}\n")
    return out


out = ser.sh("flake list") or ""
check("flake list on a new system", "not installed any extra package" in out, out.strip())
out = flake("install hello")
check("flake install hello", "rc=0" in out, out.strip())
out = ser.sh("hello") or ""
# The system speaks the language chosen in the installer (French here).
check("installed program runs, in the chosen language", "Bonjour, le monde" in out, out.strip())
out = ser.sh("flake list") or ""
check("flake list shows it", "hello" in out.split(), out.strip())
out = flake("install steam")
check("unfree package refused by default", "rc=1" in out and "flake unfree enable" in out, out.strip())
out = flake("install notapackage12345")
check("unknown package refused", "rc=1" in out and "No package named" in out, out.strip())
out = flake("remove hello")
check("flake remove hello", "rc=0" in out, out.strip())
out = ser.sh("command -v hello || echo gone") or ""
check("removed program is gone", "gone" in out, out.strip())
out = flake("rollback")
check("flake rollback", "rc=0" in out, out.strip())
out = ser.sh("command -v hello >/dev/null && echo PROGRAM-IS-BACK; flake list") or ""
check("rollback brings the program and the list back", "PROGRAM-IS-BACK" in out and "hello" in out.split(), out.strip())
out = ser.sh("hello") or ""
check("program works after rollback", "Bonjour, le monde" in out, out.strip())

monitor("quit")
try:
    vm.wait(timeout=30)
except subprocess.TimeoutExpired:
    vm.kill()

with open(f"{OUT}/results.txt", "w") as f:
    for name, ok, detail in results:
        f.write(("PASS  " if ok else "FAIL  ") + name + ("\n      " + detail.replace("\n", "\n      ") if detail and not ok else "") + "\n")
print(open(f"{OUT}/results.txt").read())
if not all(ok for _, ok, _ in results):
    sys.exit("some checks failed (see results.txt)")
log("all checks passed")
