"""Linux interfaces to the shared Tang Nano 20K. No shell, client filenames or HDL."""
from base64 import b64encode
import fcntl
import os
from pathlib import Path
import re
import secrets
import select
import shutil
import subprocess
import tempfile
import termios
import threading
import time
import tty


class LabError(Exception):
    def __init__(self, status, message):
        self.status = status
        super().__init__(message)


def _crc_entry(n):
    for _ in range(8):
        n = (n >> 1) ^ (0xA001 if n & 1 else 0)
    return n


_CRC = [_crc_entry(n) for n in range(256)]


def crc16(data):
    """CRC-16/ARC used in Gowin configuration frames."""
    value = 0
    for byte in data:
        value = (value >> 8) ^ _CRC[(value ^ byte) & 255]
    return value


def validate_fs(data):
    """Accept the single-image GW2A-18C profile emitted by IDE gowin_pack.

    Frame geometry comes from Apicula's GW2A-18C database. A design may append
    3x256 BSRAM rows. CRC covers the encoded data, before zero expansion.
    """
    bad = LabError(422, "Expected an intact Tang Nano 20K .fs from Pack in Ember")
    if data.count(b'\n') > 2140:
        raise bad
    lines = data.split(b'\n')
    if lines[-1] == b'':
        lines.pop()
    if len(lines) < 10:
        raise bad
    if lines[0].startswith(b'//'):
        if not (re.fullmatch(rb'//CheckSum: 0x[0-9a-fA-F]{4}', lines[0]) and
                re.fullmatch(rb'//UserCode: 0x[0-9a-fA-F]{8}', lines[1])):
            raise bad
        lines = lines[2:]

    def decode(line):
        if not 0 < len(line) <= 3456 or len(line) % 8 or re.search(rb'[^01]', line):
            raise bad
        return int(line, 2).to_bytes(len(line) // 8, 'big')

    h = list(map(decode, lines[:10]))
    footer = list(map(decode, lines[-6:]))
    count = len(lines) - len(h) - len(footer)
    if (count not in (1342, 2110)
            or h[:4] != [b'\xff'*20, b'\xff'*2, b'\xa5\xc3', bytes.fromhex('060000000000081b')]
            or h[4] not in (bytes.fromhex('1000000000ae0000'), bytes.fromhex('1000000000ae2000'))
            or len(h[5]) != 8 or h[5][:5] != bytes.fromhex('5100ffffff')
            or h[6:9] != [bytes.fromhex(s) for s in ('0b000000', 'd200ffff00000000', '12000000')]
            or h[9] != b'\x3b\x80' + count.to_bytes(2, 'big')
            or footer[0] != b'\xff'*18 + b'\x34\x73'
            or len(footer[1]) != 8 or footer[1][:6] != b'\x0a' + b'\x00'*5
            or footer[2:] != [b'\xff'*8, b'\x08\x00\x00\x00', b'\xff'*8, b'\xff'*2]):
        raise bad

    compressed = h[4][-2] == 0x20
    sizes = {k: n for k, n in zip(h[5][-3:], (8, 4, 2)) if k or n == 8}
    prefix = b''.join(h[3:7] + h[8:])  # SPI address is excluded from CRC.
    for line in lines[10:-6]:
        frame = decode(line)
        payload = frame[:-8]
        length = sum(sizes.get(b, 1) for b in payload) if compressed else len(payload)
        if (length != (424 if compressed else 422) or frame[-6:] != b'\xff'*6 or
                int.from_bytes(frame[-8:-6], 'little') != crc16(prefix + payload)):
            raise bad
        prefix = frame[-6:]


class Programmer:
    def __init__(self, loader, allow_flash=False, lock_fd=None):
        resolved = shutil.which(loader)
        self.loader = str(Path(resolved).absolute()) if resolved else None
        self.allow_flash = allow_flash
        self.locks = () if lock_fd is None else (lock_fd,)

    def run(self, mode, data):
        flags = {"reset": ["-r"], "flash": ["-f", "design.fs"], "sram": ["design.fs"]}
        if mode not in flags or (mode == "reset" and data):
            raise LabError(400, "Invalid board operation")
        if mode == "flash" and not self.allow_flash:
            raise LabError(403, "Persistent flash is disabled by this lab")
        if self.loader is None:
            raise LabError(503, "openFPGALoader is unavailable")
        if mode != "reset":
            data = data.replace(b"\r\n", b"\n")  # Windows packer to Linux loader
            validate_fs(data)
        # Only the operator can choose a loader. A private temporary directory
        # and fixed argv keep workspace paths and switches off the board host.
        with tempfile.TemporaryDirectory(prefix="ember-fpga-") as work:
            if data:
                (Path(work) / "design.fs").write_bytes(data)
            with tempfile.TemporaryFile() as log:
                try:
                    result = subprocess.run(
                        [self.loader, "-b", "tangnano20k", *flags[mode]],
                        cwd=work, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                        pass_fds=self.locks, timeout=120,
                        env={k: v for k, v in os.environ.items() if not k.startswith("EMBER_LAB_")})
                except subprocess.TimeoutExpired:
                    raise LabError(504, "Programmer timed out. Check board state before retrying")
                except OSError:
                    raise LabError(503, "Unable to start openFPGALoader")
                if result.returncode:
                    log.seek(max(0, log.tell() - 512))
                    detail = ' '.join(log.read().decode(errors="replace").split())
                    raise LabError(502, f"openFPGALoader exited {result.returncode}: {detail}")


class UART:
    """Single serial reader with a shared byte cursor and automatic reconnect."""
    CAPACITY = 65536

    def __init__(self, path, baud):
        self.path = path
        self.baud = baud
        self.speed = getattr(termios, f'B{baud}', None)
        if not self.speed:
            raise ValueError("Unsupported baud rate")
        self.fd = None
        self.error = "Connecting to UART" if path else None
        self.ring = bytearray()
        self.cursor = secrets.randbits(48) + 1  # detect a previous daemon's cursor
        self.lock = threading.Lock()
        self.stop = threading.Event()
        self.thread = threading.Thread(target=self._read, name="uart")

    def start(self):
        if self.path:
            self.thread.start()

    def close(self):
        self.stop.set()
        if self.thread.is_alive():
            self.thread.join()

    def _read(self):
        while not self.stop.is_set():
            fd = None
            try:
                fd = os.open(self.path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                tty.setraw(fd, termios.TCSANOW)
                settings = termios.tcgetattr(fd)
                settings[2] = termios.CS8 | termios.CREAD | termios.CLOCAL
                settings[4] = settings[5] = self.speed
                termios.tcsetattr(fd, termios.TCSANOW, settings)
                with self.lock:
                    self.fd, self.error = fd, None
                while not self.stop.is_set():
                    if not select.select([fd], [], [], 0.2)[0]:
                        continue
                    chunk = os.read(fd, 8192)
                    if not chunk:
                        raise OSError("UART disconnected")
                    with self.lock:
                        self.cursor += len(chunk)
                        self.ring.extend(chunk)
                        del self.ring[:-self.CAPACITY]
            except (OSError, termios.error) as exc:
                with self.lock:
                    self.error = f"UART unavailable: {exc}"
            finally:
                with self.lock:
                    self.fd = None
                if fd is not None:
                    os.close(fd)
            self.stop.wait(1)

    def state(self, after):
        with self.lock:
            oldest = self.cursor - len(self.ring)
            lost = bool(after and not oldest <= after <= self.cursor)
            start = 0 if lost or not after else after - oldest
            return dict(uart=self.fd is not None, baud=self.baud, error=self.error,
                        serial=b64encode(self.ring[start:]).decode(), cursor=self.cursor, lost=lost)

    def send(self, data):
        # Keep our own descriptor to avoid sending a partial upload to a
        # reconnected device if the reader sees a disconnect mid-transfer.
        with self.lock:
            if self.fd is None:
                raise LabError(503, "UART not connected")
            fd = os.dup(self.fd)
        sent = 0
        deadline = time.monotonic() + 120
        try:
            while sent < len(data):
                timeout = max(0, deadline - time.monotonic())
                if not timeout or not select.select([], [fd], [], timeout)[1]:
                    raise LabError(504, f"UART timeout after {sent} bytes")
                try:
                    sent += os.write(fd, memoryview(data)[sent:])
                except BlockingIOError:
                    continue
            # Keep the board busy until pending tty output drains.
            while int.from_bytes(fcntl.ioctl(fd, termios.TIOCOUTQ, bytes(4)), 'little'):
                if time.monotonic() >= deadline:
                    raise LabError(504, "UART transmit drain timed out")
                time.sleep(0.01)
        except OSError:
            raise LabError(503, f"UART disconnected after {sent} bytes")
        finally:
            os.close(fd)
