"""Opens an image full screen in farm on a pseudo-terminal.

usage: pty_image.py BINARY WORKDIR TRANSCRIPT DA1_REPLY

The terminal answers the device-attributes query with DA1_REPLY (for
example "?62;4c" for sixel, "?62c" for none), the cell-size query with
10x20 pixels and the final status query. Sends Down, F3 (open the image), waits, writes everything the
program printed to TRANSCRIPT.
"""

import fcntl
import os
import pty
import select
import struct
import sys
import termios
import time

binary, workdir, transcript, da1 = sys.argv[1:5]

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
    os.execve(binary, [binary], env)

output = bytearray()
answered = {b"\x1b[c": 0, b"\x1b[16t": 0, b"\x1b[5n": 0}


def pump(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        ready, _, _ = select.select([fd], [], [], 0.02)
        if not ready:
            continue
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            return
        output.extend(chunk)
        replies = (
            (b"\x1b[16t", b"\x1b[6;20;10t"),
            (b"\x1b[c", b"\x1b[" + da1.encode()),
            (b"\x1b[5n", b"\x1b[0n"),
        )
        for query, reply in replies:
            while output.count(query) > answered[query]:
                answered[query] += 1
                os.write(fd, reply)


def wait_for(needle, seconds=10.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if needle in output:
            return True
        pump(0.05)
    return False


ok = wait_for(b"Name")
if ok:
    pump(0.3)
    os.write(fd, b"\x1b[B")  # Down: onto the image
    pump(0.3)
    os.write(fd, b"\x1b[13~")  # F3
    # The caption names the protocol once the image has been decoded.
    wait_for(b"PNG 64")
    pump(1.0)
os.kill(pid, 9)
os.waitpid(pid, 0)
with open(transcript, "wb") as f:
    f.write(bytes(output))
print("ok" if ok else "timeout")
