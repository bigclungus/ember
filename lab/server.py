#!/usr/bin/env python3
"""Single-board, authenticated Ember Lab API. Bind locally and share through SSH."""
import argparse
from contextlib import contextmanager
import fcntl
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import re
import secrets
import signal
import stat
import threading
import time

from board import LabError, Programmer, UART


def read_keys(path=None):
    """The host assigns names, one per high-entropy bearer token."""
    def parse(pairs):
        keys = dict(pairs)
        if (not keys or len({name.lower() for name, _ in pairs}) != len(pairs)
                or any(not re.fullmatch(r'[A-Za-z0-9_.-][A-Za-z0-9_. -]{0,47}', name)
                       or name.endswith(" ") or not isinstance(token, str)
                       or not re.fullmatch(r'[A-Za-z0-9_-]{32,128}', token)
                       for name, token in pairs)
                or len(set(keys.values())) != len(pairs)):
            raise ValueError("Expected distinct names and unique 32–128 character tokens")
        return keys

    if path:
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW)) as f:
            info = os.fstat(f.fileno())
            if (info.st_uid != os.geteuid() or not stat.S_ISREG(info.st_mode)
                    or info.st_mode & 0o077):
                raise ValueError("Lab key file must be private, owned by this user (chmod 600)")
            raw = f.read()
    else:
        raw = os.environ.get("EMBER_LAB_KEYS", "")
    if not raw:
        raise ValueError("Provide --keys or set EMBER_LAB_KEYS_FILE")
    keys = json.loads(raw, object_pairs_hook=parse)
    if not isinstance(keys, dict):
        raise ValueError("Expected a JSON object mapping display names to tokens")
    return keys


class Bench:
    IDLE = 600
    QUEUE_IDLE = 30

    def __init__(self, uart, programmer, preview=None, clock=time.monotonic):
        self.uart = uart
        self.programmer = programmer
        self.preview = preview
        self.clock = clock
        self.lock = threading.Lock()
        self.queue = {}  # insertion order is the queue
        self.holder = self.lease = self.busy = None
        self.expires = 0
        self.claim_by = None

    def _tick(self, now):
        self.queue = {name: seen for name, seen in self.queue.items()
                      if now - seen < self.QUEUE_IDLE}
        if not self.busy and (now >= self.expires or (self.claim_by and now >= self.claim_by)):
            self.holder = self.lease = self.claim_by = None
        if not self.holder and self.queue:
            self.holder = next(iter(self.queue))
            del self.queue[self.holder]
            self.lease = secrets.token_urlsafe()
            self.expires = now + self.IDLE
            # A queued client may disconnect just before handoff. If it never
            # receives its grant, skip it instead of blocking for ten minutes.
            self.claim_by = now + self.QUEUE_IDLE

    def take(self, user):
        with self.lock:
            now = self.clock()
            self._tick(now)
            if user != self.holder:
                self.queue[user] = now
                self._tick(now)
            if user != self.holder:
                return "Joined the queue"
            self.claim_by = None
            self.expires = now + self.IDLE
            return "You have control"

    def _require(self, user, lease):
        if not lease or self.holder != user or self.lease != lease:
            raise LabError(403, "Current board lease required")
        if self.busy:
            raise LabError(409, "Board operation in progress")

    def release(self, user, lease):
        with self.lock:
            now = self.clock()
            self._tick(now)
            if user in self.queue and not lease:
                del self.queue[user]
                return "Left the queue"
            self._require(user, lease)
            self.holder = self.lease = self.claim_by = None
            self._tick(now)
            return "Control released"

    def authorize_upload(self, user, lease):
        # Reject spectators before allocating an upload buffer. Recheck the
        # same lease after the entire body has arrived, under the busy lock.
        with self.lock:
            self._tick(self.clock())
            self._require(user, lease)

    def operate(self, user, lease, op, data):
        with self.lock:
            self._tick(self.clock())
            self._require(user, lease)
            self.busy = op
        # Leave /state and spectators responsive while blocking on the hardware.
        # Neither a disconnect nor an expired lease can transfer a busy board.
        try:
            if op == "uart":
                self.uart.send(data)
                return f"Sent {len(data)} UART bytes"
            self.programmer.run(op, data)
            return {"sram":"Programmed SRAM", "flash":"Programmed flash", "reset":"Board reset"}[op]
        finally:
            with self.lock:
                self.busy = None
                self.expires = self.clock() + self.IDLE

    def has_preview(self):
        if self.preview:
            try:
                meta = self.preview.stat()
                return (stat.S_ISREG(meta.st_mode) and 0 < meta.st_size <= 2097152
                        and 0 <= time.time() - meta.st_mtime < 5)
            except OSError:
                pass
        return False

    def image(self):
        if self.has_preview():
            try:
                with self.preview.open("rb") as f:
                    data = f.read(2097153)
                if len(data) <= 2097152 and data.startswith(b'\xff\xd8') and data.endswith(b'\xff\xd9'):
                    return data
            except OSError:
                pass
        raise LabError(404, "No current preview")

    def state(self, user, after):
        with self.lock:
            now = self.clock()
            self._tick(now)
            if user in self.queue:
                self.queue[user] = now
            mine = self.holder == user
            if mine:
                self.claim_by = None
            remaining = max(0, math.ceil((self.claim_by or self.expires) - now))
            state = dict(me=user, holder=self.holder, mine=mine,
                         lease=self.lease if mine else None,
                         remaining=remaining if self.holder else 0,
                         queue=list(self.queue), busy=self.busy)
        return dict(**state, **self.uart.state(after), preview=self.has_preview(),
                    programmer=bool(self.programmer.loader), persistent=self.programmer.allow_flash)


def dispatch(bench, user, path, lease, size, read, *, get):
    """Both transports authenticate user first. Validate and operate under one policy."""
    if get:
        if size:
            raise LabError(400, "Unexpected request body")
        match = re.fullmatch(r'/state(?:\?after=([0-9]{1,20}))?', path)
        if match:
            return bench.state(user, int(match[1] or 0))
        if path == "/preview.jpg":
            return bench.image()
        raise LabError(400, "Expected /state?after=N or /preview.jpg")

    operations = {"/take":"take", "/release":"release", "/uart":"uart", "/reset":"reset",
                  "/flash":"sram", "/flash?mode=sram":"sram", "/flash?mode=flash":"flash"}
    op = operations.get(path)
    if not op:
        raise LabError(400, "Unknown operation or mode")
    limit = {"sram":8388608, "flash":8388608, "uart":1048576}.get(op, 0)
    if size > limit:
        raise LabError(413, f"Maximum payload is {limit} bytes")
    if limit and not size:
        raise LabError(400, "Empty upload")
    if op == "take":
        message = bench.take(user)
    elif op == "release":
        message = bench.release(user, lease)
    else:
        bench.authorize_upload(user, lease)
        data = read(size)
        if len(data) != size:
            raise LabError(400, "Incomplete upload")
        message = bench.operate(user, lease, op, data)
    return {"message": message}


class Handler(BaseHTTPRequestHandler):
    timeout = 20

    def log_message(self, *args):
        pass  # Neither credentials nor serial traffic belong in HTTP logs.

    def _user(self):
        auth = self.headers.get("Authorization", "")
        if auth.isascii() and len(self.headers.get_all("Authorization", [])) == 1:
            for name, key in self.server.keys.items():
                if secrets.compare_digest(auth, "Bearer " + key):
                    return name
        raise LabError(401, "Check the lab token")

    def _dispatch(self):
        bench = self.server.bench
        user = self._user()
        sizes = self.headers.get_all("Content-Length", [])
        size = sizes[0] if sizes else "0"
        if (len(sizes) > 1 or "Transfer-Encoding" in self.headers
                or not re.fullmatch(r'[0-9]{1,10}', size)):
            raise LabError(400, "Expected a fixed Content-Length")
        lease = self.headers.get("X-Ember-Lease")
        return dispatch(bench, user, self.path, lease, int(size), self.rfile.read,
                        get=self.command == "GET")

    def do_GET(self):
        status = 200
        try:
            result = self._dispatch()
        except LabError as err:
            status, result = err.status, {"error": str(err)}
        except OSError:
            status, result = 503, {"error": "Lab I/O error. Check board state"}
        is_image = isinstance(result, bytes)
        body = result if is_image else json.dumps(result).encode()
        try:
            self.send_response(status)
            self.send_header("Content-Type", "image/jpeg" if is_image else "application/json")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except OSError:
            pass  # A disconnected IDE doesn't cancel an in-flight flash.

    do_POST = do_GET


class Server(ThreadingHTTPServer):
    daemon_threads = False  # wait for programming on a normal shutdown

    def __init__(self, address, bench, keys):
        self.bench = bench
        self.keys = keys
        super().__init__(address, Handler)


def add_hardware_args(parser):
    parser.add_argument("--tty", default="/dev/ttyUSB1", help="serial port, '-' disables UART")
    parser.add_argument("--baud", type=int, default=115200)
    parser.add_argument("--loader", default="openFPGALoader")
    parser.add_argument("--allow-flash", action="store_true", help="allow persistent programming")
    parser.add_argument("--preview", type=Path, help="latest HDMI capture JPEG")


@contextmanager
def open_bench(args):
    """Keep the board locked until all in-flight operations have drained."""
    uart = UART(None if args.tty == "-" else args.tty, args.baud)
    # The lock survives a server crash during programming via the loader's
    # inherited descriptor. A second daemon must not start a parallel session.
    lock = os.open("/tmp/ember-tangnano20k.lock", os.O_RDWR | os.O_NOFOLLOW | os.O_CREAT, 0o600)
    try:
        info = os.fstat(lock)
        if not stat.S_ISREG(info.st_mode) or info.st_uid != os.geteuid():
            raise ValueError("Unsafe or foreign board lock file")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("The board service is already running") from None
        programmer = Programmer(args.loader, args.allow_flash, lock)
        uart.start()
        yield Bench(uart, programmer, args.preview)
    finally:
        uart.close()
        os.close(lock)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=9173)
    parser.add_argument("--keys", type=Path, default=os.environ.get("EMBER_LAB_KEYS_FILE"))
    add_hardware_args(parser)
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        keys = read_keys(args.keys)
        with open_bench(args) as bench, Server(("127.0.0.1", args.port), bench, keys) as server:
            print(f"Ember Lab listening on 127.0.0.1:{server.server_port}", flush=True)
            server.serve_forever()
    except KeyboardInterrupt:
        pass
    except (ValueError, OSError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
