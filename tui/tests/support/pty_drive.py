"""Drives the farm binary in a pseudo-terminal for the PTY smoke test.

usage: pty_drive.py BINARY WORKDIR CWD_FILE TRANSCRIPT

Starts BINARY in WORKDIR on a 100x30 pseudo-terminal, answers the
terminal-capability query, sends: Down, Enter, F7, "newdir", Enter, F10,
Enter, and waits for the process to exit. Writes everything the program
printed to TRANSCRIPT and prints the exit status (or "timeout") on stdout.
"""

import fcntl
import os
import pty
import select
import struct
import sys
import termios
import time

binary, workdir, cwd_file, transcript = sys.argv[1:5]

pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    os.chdir(workdir)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": workdir,
        "TERM": "xterm-256color",
        "XDG_DATA_HOME": os.path.join(workdir, ".data"),
    }
    os.execve(binary, [binary, "--cwd-file", cwd_file], env)

output = bytearray()
answered = 0


def pump(seconds):
    """Reads output for up to `seconds`, answering device-attribute queries."""
    global answered
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        ready, _, _ = select.select([fd], [], [], 0.02)
        if not ready:
            continue
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        output.extend(chunk)
        while output.count(b"\x1b[c") > answered:
            answered += 1
            os.write(fd, b"\x1b[?62c")
    return True


def wait_for(needle, seconds=10.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if needle in output:
            return True
        if not pump(0.05):
            return needle in output
    return False


def send(data, settle=0.3):
    os.write(fd, data)
    pump(settle)


ok = wait_for(b"Name")
if ok:
    send(b"\x1b[B")  # Down
    send(b"\r", settle=0.3)  # Enter: into the directory
    ok = wait_for(b"root/sub")  # the panel title shows the new folder
    if ok:
        pump(0.5)  # let the listing finish loading
        send(b"\x1b[18~")  # F7
        ok = wait_for(b"Make folder")
if ok:
    send(b"newdir", settle=0.6)
    send(b"\r", settle=0.8)
    send(b"\x1b[21~")  # F10
    ok = wait_for(b"quit farm")
if ok:
    send(b"\r")

status = "timeout"
deadline = time.monotonic() + 10.0
while time.monotonic() < deadline:
    pump(0.05)
    done, code = os.waitpid(pid, os.WNOHANG)
    if done:
        status = str(os.waitstatus_to_exitcode(code))
        break
else:
    os.kill(pid, 9)
    os.waitpid(pid, 0)
pump(0.2)

with open(transcript, "wb") as f:
    f.write(bytes(output))
print(status)
