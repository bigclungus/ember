#!/usr/bin/env python3
"""Connect one Ember Lab board to a trusted HTTPS relay, with no inbound listener."""
import argparse
import base64
from collections import OrderedDict
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import signal
import ssl
import stat
import sys
import threading
import time
from urllib.parse import urlsplit

from board import LabError
from server import add_hardware_args, dispatch, open_bench

RELAY = "https://apps.clung.us/ember-lab"
# One 8 MiB bitstream in base64, plus request metadata.
MAX_POLL = 4 * ((8388608 + 2) // 3) + 65536
WORKERS = 8
# Result workers can outlive an intermediary's idle keep-alive timeout.
# Keep an active UART session fast, but never risk a cold request on an
# old socket. The bridge must not replay a board operation or its POST.
MAX_IDLE = 3


def host_key(path):
    if path is None:
        return secrets.token_hex(32)
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as f:
        info = os.fstat(f.fileno())
        if (not stat.S_ISREG(info.st_mode) or stat.S_IMODE(info.st_mode) != 0o600
                or info.st_uid != os.geteuid()):
            raise ValueError("Host key must be owned by the service account with mode 0600")
        raw = f.read(67)
    if not re.fullmatch(rb"[a-fA-F0-9]{64}(?:\r?\n)?", raw):
        raise ValueError("Expected a 64-digit hex host key")
    return raw.strip().decode("ascii")


def fingerprint(key):
    return hashlib.sha256(key.encode("ascii")).hexdigest()


class Relay:
    """Only the operator selects the relay. Never follow redirects or retry POSTs."""

    def __init__(self, url, key):
        endpoint = urlsplit(url)
        if (endpoint.scheme != "https" or not endpoint.hostname or endpoint.username is not None
                or endpoint.password is not None or endpoint.query or endpoint.fragment
                or not re.fullmatch(r"[/a-zA-Z0-9._~-]*", endpoint.path)
                or ".." in endpoint.path.split("/")):
            raise ValueError("Use a trusted HTTPS relay URL without credentials or query parameters")
        self.host, self.port = endpoint.hostname, endpoint.port
        self.prefix = endpoint.path.rstrip("/") + "/bridge/"
        self.headers = {"Authorization": "Bearer " + key, "Content-Type": "application/json"}
        self.context = ssl.create_default_context()
        self.local = threading.local()

    def post(self, action, body, limit):
        conn = getattr(self.local, "connection", None)
        if conn is not None and time.monotonic() - self.local.last_response >= MAX_IDLE:
            conn.close()
            self.local.connection = conn = None
        if conn is None:
            conn = http.client.HTTPSConnection(self.host, self.port, timeout=25, context=self.context)
            self.local.connection = conn
        try:
            conn.request("POST", self.prefix + action, body=body, headers=self.headers)
            with conn.getresponse() as response:
                if response.status not in (200, 204):
                    raise OSError("Relay request refused")
                data = response.read(limit + 1)
                if len(data) > limit:
                    raise ValueError("Relay response exceeds limit")
                self.local.last_response = time.monotonic()
                return None if response.status == 204 else data
        except Exception:
            self.local.connection = None
            conn.close()
            raise

    def poll(self):
        data = self.post("poll", b"", MAX_POLL)
        return None if data is None else json.loads(data)

    def result(self, reply):
        self.post("result", json.dumps(reply).encode(), 65536)


def handle(bench, job):
    """The relay authenticates IDE users. Only Bench grants a device lease."""
    try:
        user, path, lease, body = job.get("user"), job.get("path"), job.get("lease"), job.get("body")
        if (not isinstance(user, str) or not user.strip() or len(user) > 128 or not user.isprintable()
                or not isinstance(path, str) or len(path) > 128
                or not isinstance(body, str) or (lease is not None
                and (not isinstance(lease, str) or len(lease) > 128))):
            raise LabError(400, "Malformed board request")
        data = base64.b64decode(body, validate=True)
        result = dispatch(bench, user, path, lease, len(data), lambda _: data,
                          get=path.partition("?")[0] in ("/state", "/preview.jpg"))
        status = 200
    except ValueError:
        status, result = 400, {"error": "Malformed board request"}
    except LabError as exc:
        status, result = exc.status, {"error": str(exc)}
    except OSError:
        status, result = 503, {"error": "Lab I/O error. Check board state"}
    raw = result if isinstance(result, bytes) else json.dumps(result).encode()
    return {"id": job["id"], "status": status, "body": base64.b64encode(raw).decode("ascii")}


def deliver(bench, relay, job):
    try:
        relay.result(handle(bench, job))
    except Exception:
        # A lost response does not mean a device operation failed. Log neither
        # identifiers nor request/response bodies, and never replay the action.
        print("Board result unavailable. Verify device state before retrying.", file=sys.stderr)


def run(bench, relay):
    # One consumer preserves delivery order. Dispatch in parallel so a
    # two-minute programmer operation cannot starve status or queue requests.
    recent = OrderedDict()
    pending = set()
    delay = 1
    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        while True:
            if len(pending) == WORKERS:
                _, pending = wait(pending, return_when=FIRST_COMPLETED)
            try:
                job = relay.poll()
                if job is not None:
                    identifier = job.get("id") if isinstance(job, dict) else None
                    if not isinstance(identifier, str) or not re.fullmatch(r"[A-Za-z0-9_.-]{1,128}", identifier):
                        raise ValueError("Invalid request ID")
                    if identifier not in recent:
                        recent[identifier] = None
                        if len(recent) > 8192:
                            recent.popitem(last=False)
                        pending.add(pool.submit(deliver, bench, relay, job))
                delay = 1
            except (OSError, http.client.HTTPException, ValueError, RecursionError):
                if delay == 1:
                    print("Waiting for relay authorization or connectivity.", file=sys.stderr)
                time.sleep(delay)
                delay = min(delay * 2, 10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--relay", default=RELAY)
    keys = parser.add_mutually_exclusive_group(required=True)
    keys.add_argument("--pair", action="store_true", help="create a temporary key for this process only")
    keys.add_argument("--key-file", type=Path, help="service-owned private host key")
    add_hardware_args(parser)
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        key = host_key(args.key_file)
        relay = Relay(args.relay, key)
        with open_bench(args) as bench:
            # The relay operator approves this public fingerprint out of band.
            print(fingerprint(key), flush=True)
            run(bench, relay)
    except KeyboardInterrupt:
        pass
    except (ValueError, OSError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
