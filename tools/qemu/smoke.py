#!/usr/bin/env python3
"""Boot a real UEFI image, then test shell, exec/wait and RAM filesystem.

Usage: python3 tools/qemu/smoke.py [arch] [--media disk|iso] [--timeout 60]
A kernel banner alone is never a successful test. Serial logs survive failure.
"""
import argparse
import os
from pathlib import Path
import selectors
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arch", nargs="?", default="x86_64")
    parser.add_argument("--media", choices=("disk", "iso"), default="disk")
    parser.add_argument("--timeout", type=float, default=60)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    log = root / "logs" / f"{args.arch}-{args.media}-smoke.log"
    log.parent.mkdir(exist_ok=True)
    process = subprocess.Popen(
        ["bash", str(root / "tools/qemu/run.sh"), args.arch],
        cwd=root, env={**os.environ, "MEDIA": args.media},
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    # Each command must finish and produce a new prompt. The final pwd marker
    # is not present in the command text, so terminal echo cannot fake success.
    commands = [b"mkdir /smoke\n", b"touch /smoke/probe\n", b"ls /smoke\n", b"uname\n", b"cd /smoke\n", b"pwd\n"]
    selector = selectors.DefaultSelector()
    selector.register(process.stdout, selectors.EVENT_READ)
    received = bytearray()
    phase = 0
    deadline = time.monotonic() + args.timeout
    try:
        with log.open("wb") as output:
            while time.monotonic() < deadline:
                for key, _ in selector.select(timeout=0.2):
                    chunk = os.read(key.fd, 65536)
                    if not chunk:
                        raise RuntimeError(f"QEMU exited ({process.poll()})")
                    output.write(chunk)
                    output.flush()
                    received.extend(chunk)
                normalized = bytes(received).replace(b"\r", b"")
                if b"PANIC" in normalized or b"panic:" in normalized:
                    raise RuntimeError("guest panic")
                prompt = b"root:/smoke> " if phase >= 5 else b"root:/> "
                if prompt in normalized:
                    if phase == len(commands):
                        if b"\n/smoke\n" not in normalized:
                            raise RuntimeError("pwd did not report /smoke")
                        print(f"PASS {args.arch} {args.media}: userspace, fork/exec/wait, mkdir/touch/ls/cd/pwd ({log})")
                        return
                    if phase == 3 and b"probe" not in normalized:
                        raise RuntimeError("created file missing from ls output")
                    if phase == 4 and b"Minix" not in normalized and b"MINIX" not in normalized:
                        raise RuntimeError("uname returned no system name")
                    received.clear()
                    process.stdin.write(commands[phase])
                    process.stdin.flush()
                    phase += 1
                if process.poll() is not None:
                    raise RuntimeError(f"QEMU exited ({process.returncode})")
            raise RuntimeError(f"timeout after {args.timeout:g}s; completed {phase}/{len(commands)} commands")
    finally:
        selector.close()
        process.terminate()
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError) as error:
        raise SystemExit(f"FAIL: {error}")
