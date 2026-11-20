#!/usr/bin/env python3
"""Boot a real UEFI image and test serial, keyboard, exec/wait and RAMFS.

Usage: python3 tools/qemu/smoke.py [arch] [--media disk|iso] [--timeout 60] [--display]
A kernel banner alone is never a successful test. Serial logs survive failure.
"""
import argparse
import json
import os
from pathlib import Path
import re
import selectors
import socket
import subprocess
import tempfile
import time


class PromptTimeout(RuntimeError):
    pass


class Qmp:
    def __init__(self, path, deadline, process):
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(5)
        while True:
            try:
                self.socket.connect(str(path))
                break
            except (FileNotFoundError, ConnectionRefusedError):
                status = process.poll()
                if status is not None:
                    self.socket.close()
                    raise RuntimeError(f"QEMU exited ({status}) before QMP was available")
                if time.monotonic() >= deadline:
                    self.socket.close()
                    raise RuntimeError("QMP socket did not become available")
                time.sleep(0.05)
        self.stream = self.socket.makefile("rwb")
        try:
            if "QMP" not in json.loads(self.stream.readline()):
                raise RuntimeError("invalid QMP greeting")
            self.command("qmp_capabilities")
        except (ValueError, RuntimeError, OSError):
            self.close()
            raise

    def close(self):
        self.stream.close()
        self.socket.close()

    def command(self, name, /, **arguments):
        self.stream.write(json.dumps({"execute": name, "arguments": arguments}).encode() + b"\n")
        self.stream.flush()
        for line in self.stream:
            response = json.loads(line)
            if "error" in response:
                raise RuntimeError(f"QMP {name}: {response['error']}")
            if "return" in response:
                return response["return"]
        raise RuntimeError(f"QMP disconnected during {name}")

    def keys(self, keys):
        for chord in keys.split():
            codes = chord.split("+")
            events = [
                {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": code}}}
                for down, ordered in ((True, codes), (False, reversed(codes)))
                for code in ordered
            ]
            self.command("input-send-event", events=events)
            time.sleep(0.04)


def read_screenshot(path):
    image = path.read_bytes()
    header = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\n", image)
    if header is None:
        raise RuntimeError("invalid QEMU PPM screenshot")
    width, height = map(int, header.groups())
    stride = width * 3
    pixels = image[header.end():]
    if len(pixels) != stride * height:
        raise RuntimeError("truncated QEMU screenshot")
    return tuple(pixels[offset:offset + stride] for offset in range(0, len(pixels), stride))


def capture(qmp, path):
    # Serial bytes are sent before the framebuffer write. Let that write
    # and any corresponding transfer finish before sampling the scanout.
    time.sleep(0.2)
    qmp.command("screendump", filename=str(path), format="ppm")
    return read_screenshot(path)


def text_bands(rows):
    bands = []
    band = []
    for row in rows:
        ink = row.rstrip(b"\0")
        if ink:
            band.append(ink)
        elif band:
            bands.append(tuple(band))
            band.clear()
    if band:
        bands.append(tuple(band))
    return bands


def run_checks(process, selector, qmp, output, boot_timeout, command_timeout, arch, display, reference,
               repetitions=1):
    received = bytearray()
    prompt = b"root:/> "

    def wait_for_prompt(stage, timeout):
        deadline = time.monotonic() + timeout
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise PromptTimeout(f"{stage}: timed out after {timeout:g}s waiting for {prompt!r}")
            for key, _ in selector.select(timeout=min(0.2, remaining)):
                chunk = os.read(key.fd, 65536)
                if not chunk:
                    raise RuntimeError(f"{stage}: QEMU exited ({process.poll()})")
                output.write(chunk)
                output.flush()
                received.extend(chunk)
            normalized = bytes(received).replace(b"\r", b"")
            if b"PANIC" in normalized or b"panic:" in normalized:
                raise RuntimeError(f"{stage}: guest panic")
            if normalized.endswith(prompt):
                received.clear()
                return normalized

    def run(command, expected=None, *, keys=False, exit_status=None, stage=None):
        if keys:
            qmp.keys(command)
        else:
            process.stdin.write(command.encode() + b"\n")
            process.stdin.flush()
        stage = stage or command
        response = wait_for_prompt(stage, command_timeout)
        failures = re.findall(rb"\[[^\n]+ exited with status (\d+)\]\n", response)
        expected_failures = [] if exit_status is None else [str(exit_status).encode()]
        if failures != expected_failures or b"ush: exec failed\n" in response:
            raise RuntimeError(f"{stage}: unexpected command result {response!r}")
        if expected is not None and expected not in response:
            raise RuntimeError(f"{stage}: missing output {expected!r}")
        return response

    def check_logo(stage):
        rows = capture(qmp, display.with_name(f"{display.name}-{stage}.ppm"))
        bands = text_bands(rows)[-6:]
        if len(bands) != 6 or min(max(map(len, band)) for band in bands[:-1]) < 650 * 3:
            raise RuntimeError(f"{stage}: full-width logo is missing or wrapped")
        if reference is not None:
            expected = read_screenshot(reference.with_name(f"{reference.name}-{stage}.ppm"))
            if bands != text_bands(expected)[-6:]:
                raise RuntimeError(f"{stage}: logo pixels differ from x86_64")

    wait_for_prompt("boot", boot_timeout)
    if display:
        check_logo("boot")
    run("mkdir /smoke")
    if display:
        run("/sbin/smoke-abi", b"\nguest ABI checks passed\n")
        run("echo archive-data > /smoke/original")
        run("/sbin/tar -cf /smoke/archive.tar /smoke/original")
        run("/sbin/tar -tf /smoke/archive.tar", b"\nsmoke/original\n")
        run("echo stale-data-that-must-be-truncated > /smoke/original")
        run("/sbin/tar -xf /smoke/archive.tar")
        run("cat /smoke/original", b"\narchive-data\n")
        run("echo incomplete > /smoke/broken.tar")
        run("/sbin/tar -tf /smoke/broken.tar", b"\ntar: unexpected end of file\n", exit_status=1)
        run("/sbin/gzip -k9 /smoke/original")
        run("/sbin/gzip -t /smoke/original.gz")
        run("/sbin/gzip -l /smoke/original.gz", b" 13 /smoke/original.gz\n")
        run("/sbin/gzip -dc /smoke/original.gz", b"\narchive-data\n")
        run("/sbin/gzip -dk /smoke/original.gz", b"output already exists\n", exit_status=1)
        run("echo stale > /smoke/original")
        run("/sbin/gzip -dfk /smoke/original.gz")
        run("cat /smoke/original", b"\narchive-data\n")
        run("/sbin/gzip -c < /smoke/original > /smoke/stdin.gz")
        run("/sbin/gzip -d < /smoke/stdin.gz", b"\narchive-data\n")
        run("echo invalid-gzip-data > /smoke/broken.gz")
        run("echo previous-output > /smoke/broken")
        run("/sbin/gzip -df /smoke/broken.gz", b"invalid gzip header\n", exit_status=1)
        run("cat /smoke/broken", b"\nprevious-output\n")
        run("echo first:12 > /smoke/awk-input")
        run("/sbin/echo -n last:7 >> /smoke/awk-input")
        run('/sbin/awk -F : -v offset=5 BEGIN{print("start")}{print($1"="$2+offset)}END{print(NR)} /smoke/awk-input',
            b"\nstart\nfirst=17\nlast=12\n2\n")
        response = run("/sbin/awk -F: $2>9{print($NF)} < /smoke/awk-input", b"\n12\n")
        if b"\n7\n" in response:
            raise RuntimeError(f"awk printed a record rejected by the filter: {response!r}")
        run("/sbin/awk {print( /smoke/awk-input", b"\nawk: expected expression\n", exit_status=1)
    run("touch /smoke/probe")
    run("ls /smoke", b"\nprobe\n")
    run("uname", b"\nMinix3-Rust\n" + arch.encode() + b"\n")
    run("echo smoke-data > /smoke/data")
    run("/sbin/echo smoke-tail >> /smoke/data")
    run("cat /smoke/data", b"\nsmoke-data\nsmoke-tail\n")
    run("cp /smoke/data /smoke/copy")
    run("mv /smoke/copy /smoke/moved")
    run("chmod 600 /smoke/moved")
    run("stat /smoke/moved", b"\n/smoke/moved: regular file, size=22, mode=0o600\n")
    run("chmod u+x,g=r /smoke/moved")
    run("stat /smoke/moved", b"\n/smoke/moved: regular file, size=22, mode=0o740\n")
    run("chmod a+z /smoke/moved", b"\nchmod: invalid mode a+z\n", exit_status=1)
    run("mkdir /smoke/modes")
    run("mkdir /smoke/modes/nested")
    run("touch /smoke/modes/nested/file")
    run("chmod -R g+w /smoke/modes")
    run("stat /smoke/modes/nested /smoke/modes/nested/file",
        b"\n/smoke/modes/nested: directory, size=0, mode=0o775\n"
        b"/smoke/modes/nested/file: regular file, size=0, mode=0o664\n")
    run("ln /smoke/moved /smoke/linked")
    run("head -n 1 /smoke/linked", b"\nsmoke-data\n")
    run("tail -n 1 /smoke/linked", b"\nsmoke-tail\n")
    run("tail -n 1 < /smoke/linked", b"\nsmoke-tail\n")
    run("tail --lines=+2 - > /smoke/last < /smoke/linked")
    run("cat /smoke/last", b"\nsmoke-tail\n")
    run("tail -n nope /smoke/linked", b"\nusage: tail", exit_status=1)
    run("wc /smoke/linked", b"\n2 2 22 /smoke/linked\n")
    run("rm /smoke/linked")
    run("cat /smoke/linked", b"\ncat: cannot open /smoke/linked\n", exit_status=1)
    run("cat /smoke/moved", b"\nsmoke-data\nsmoke-tail\n")
    run("mkdir /smoke/empty")
    run("rmdir /smoke/empty")
    run("stat /smoke/empty", b"\nstat: cannot stat \n/smoke/empty\n", exit_status=1)
    run("/sbin/echo 键盘输入与滚屏", "\n键盘输入与滚屏\n".encode())
    run("/sbin/echo 键盘输入 > /smoke/utf8")
    run("/sbin/echo 与滚屏 >> /smoke/utf8")
    run("head -n 1 /smoke/utf8", "\n键盘输入\n".encode())
    run("tail -n 1 /smoke/utf8", "\n与滚屏\n".encode())
    run("ps", b"\nPID  STATE  NAME              TICKS\n")
    if not re.search(rb"\nup \d+ s \(\d+ ticks\)\n", run("uptime")):
        raise RuntimeError("uptime: missing elapsed time")
    run("kill smoke-no-such-process", exit_status=1)
    for iteration in range(1, repetitions + 1):
        cycle = f"{iteration}/{repetitions}"
        started = time.monotonic()
        run("sleep 1", stage=f"sleep 1 ({cycle})")
        if time.monotonic() - started < 0.8:
            raise RuntimeError(f"sleep 1 ({cycle}) returned without waiting")
        run("b a d ctrl+c", b"bad^C\n", keys=True, stage=f"QMP Ctrl+C ({cycle})")
    run("b a d ctrl_r+u u n a tab ret", b"\nMinix3-Rust\n", keys=True)
    run("e c h o spc shift_r+k shift+e shift+y x backspace ret", b"\nKEY\n", keys=True)
    run("e c h o spc caps_lock a shift_r+a caps_lock kp_divide kp_enter",
        b"\nAa/\n", keys=True, stage="QMP Caps Lock and numeric keypad")
    run("echo 中文\x7f", "\n中\n".encode())
    run("无效输入\x15echo 重输", "\n重输\n".encode())
    run("export SMOKE_UTF8=中文")
    run("echo $SMOKE_UTF8", "\n中文\n".encode())
    run("unset SMOKE_UTF8")
    run("export SMOKE_UTF8", b"\nunset\n")
    prompt = b"root:/smoke> "
    run("c d spc slash s m o tab ret", keys=True)
    run("p w d ret", b"\n/smoke\n", keys=True)
    run("/sbin/pwd", b"\n/smoke\n")
    if display:
        edit_screens = []
        for scenario, command in (("typed", "echo 中"), ("erased", "echo 中文\x7f")):
            run("clear")
            run(command, "\n中\n".encode())
            edit_screens.append(capture(qmp, display.with_name(f"{display.name}-{scenario}.ppm")))
        if edit_screens[0] != edit_screens[1]:
            raise RuntimeError("display: backspace did not erase the full-width glyph")

        def render(fixture, expected):
            run("clear")
            run(f"cat /etc/smoke-{fixture}", expected)
            return capture(qmp, display.with_name(f"{display.name}-{fixture}.ppm"))

        tabs = render("tabs", b"\nRow49\tABCDEFGHIJK 49\n")
        spaces = render("text", b"\nRow49   ABCDEFGHIJK 49\n")
        if tabs != spaces:
            raise RuntimeError("display: tab-expanded and space-aligned screenshots differ")
        tail = render("tail", b"\nRow49   ABCDEFGHIJK 49\n")
        tail_bands = text_bands(tail)
        if len(tail_bands) != 5 or text_bands(spaces)[-4:] != tail_bands[-4:]:
            raise RuntimeError("display: scrolled text differs from freshly rendered text")
        utf8 = render("utf8", "\nConsole UTF-8: 键盘输入与滚屏\n".encode())
        wide_tab = render("wide-tab", "\n中文X\tMIXED\n".encode())
        wide_spaces = render("wide-spaces", "\n中文X   MIXED\n".encode())
        tab_bands, space_bands = text_bands(wide_tab), text_bands(wide_spaces)
        if len(tab_bands) != 3 or len(space_bands) != 3 or tab_bands[1:] != space_bands[1:]:
            raise RuntimeError("display: tab stop differs after full-width glyphs")
        glyphs = []
        for index, text in enumerate(("中文", "汉字")):
            run(f"/sbin/echo {text} > /smoke/glyphs")
            run("clear")
            run("cat /smoke/glyphs", f"\n{text}\n".encode())
            rows = capture(qmp, display.with_name(f"{display.name}-glyphs-{index}.ppm"))
            bands = text_bands(rows)
            if len(bands) != 3:
                raise RuntimeError(f"display: expected a visible glyph line for {text!r}")
            glyphs.append(bands[1])
        if glyphs[0] == glyphs[1]:
            raise RuntimeError("display: distinct Chinese text rendered as identical glyphs")
        if reference is not None:
            for fixture, actual, lines in (("text", spaces, 4), ("utf8", utf8, 3),
                                           ("wide-spaces", wide_spaces, 3)):
                expected = read_screenshot(reference.with_name(f"{reference.name}-{fixture}.ppm"))
                actual_bands = text_bands(actual)[-lines:]
                if len(actual_bands) != lines or actual_bands != text_bands(expected)[-lines:]:
                    raise RuntimeError(f"display: {fixture} glyphs differ from x86_64")
    prompt = b"root:/> "
    run("exit", b" exited with status 0; restarting\n")
    if display:
        check_logo("respawn")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arch", nargs="?", default="x86_64")
    parser.add_argument("--media", choices=("disk", "iso"), default="disk")
    parser.add_argument("--timeout", type=float, default=60, help="seconds to wait for the first shell prompt")
    parser.add_argument("--command-timeout", type=float, default=15, help="seconds to wait for each command's prompt")
    parser.add_argument("--repeat-sleep-keyboard", type=int, default=1,
                        help="number of consecutive sleep, wait and keyboard interrupt checks")
    parser.add_argument("--display", action="store_true", help="run guest ABI probes and check screenshots using build/smoke/ images")
    parser.add_argument("--compare-x86", action="store_true", help="compare text and UTF-8 with the x86_64 display run for this medium")
    parser.add_argument("--log-dir", type=Path, help="store logs and reference screenshots in this directory (default: logs/)")
    args = parser.parse_args()
    if not (0 < args.timeout < float("inf") and 0 < args.command_timeout < float("inf")):
        parser.error("timeouts must be finite and positive")
    if args.repeat_sleep_keyboard < 1:
        parser.error("--repeat-sleep-keyboard must be positive")
    if args.compare_x86 and (not args.display or args.arch == "x86_64"):
        parser.error("--compare-x86 requires --display on a non-x86_64 architecture")
    root = Path(__file__).resolve().parents[2]
    build_dir = Path(os.environ.get("MINIX_BUILD_DIR", root / "build")).resolve()
    if args.display:
        build_dir /= "smoke"
    build_dir /= args.arch
    image = build_dir / ("image.img" if args.media == "disk" else "image.iso")
    if not image.is_file() or (args.display and not all(
        (build_dir / "system/sbin" / name).is_file() for name in ("smoke-abi", "tar", "gzip", "awk")
    )):
        build = "SMOKE_FIXTURES=1 bash build.sh" if args.display else "bash build.sh"
        parser.error(f"missing image or fixtures at {build_dir}; run {build} {args.arch}")
    log_dir = args.log_dir.resolve() if args.log_dir is not None else root / "logs"
    log = log_dir / f"{args.arch}-{args.media}-smoke.log"
    log_dir.mkdir(parents=True, exist_ok=True)
    reference = log.with_name(f"x86_64-{args.media}-smoke") if args.compare_x86 else None
    with tempfile.TemporaryDirectory(prefix="minix-qmp-") as temporary:
        qmp_path = Path(temporary) / "qmp"
        process = subprocess.Popen(
            ["bash", str(root / "tools/qemu/run.sh"), args.arch, str(build_dir),
             "-qmp", f"unix:{qmp_path},server=on,wait=off"],
            cwd=root, env={**os.environ, "MEDIA": args.media},
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        try:
            with selectors.DefaultSelector() as selector, log.open("wb") as output:
                selector.register(process.stdout, selectors.EVENT_READ)
                qmp = Qmp(qmp_path, time.monotonic() + min(args.timeout, 5), process)
                try:
                    run_checks(process, selector, qmp, output, args.timeout, args.command_timeout, args.arch,
                               log.with_suffix("") if args.display else None, reference,
                               repetitions=args.repeat_sleep_keyboard)
                except PromptTimeout:
                    try:
                        qmp.command("stop")
                        registers = qmp.command("human-monitor-command", **{"command-line": "info registers"})
                        log.with_suffix(".registers").write_text(registers)
                    except (RuntimeError, OSError, ValueError):
                        pass
                    raise
                finally:
                    qmp.close()
        except (RuntimeError, OSError) as error:
            raise RuntimeError(f"{error} (see {log})") from error
        finally:
            process.terminate()
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            with process.stdout, log.open("ab") as output:
                output.write(process.stdout.read())
    display_check = ", guest ABI, tar/gzip/awk, framebuffer logo/tabs/scroll/UTF-8" if args.display else ""
    if reference is not None:
        display_check += " (x86_64 pixel parity)"
    print(f"PASS {args.arch} {args.media}: serial, keyboard/Tab, shell respawn, applets, fork/exec/wait, sleep, RAMFS{display_check} ({log})")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError) as error:
        raise SystemExit(f"FAIL: {error}")
