"""Opt-in physical test. Only pass the bitstream built by verify_uart_probe.

Run on the idle USB host in place of the normal service. This replaces the
volatile design and leaves flash untouched. No credentials leave the process.
"""
from base64 import b64decode
from http.client import HTTPConnection
from pathlib import Path
import argparse
import json
import os
import secrets
import subprocess
import sys
import time


def exercise(port, owner, observer, image):
    def request(path, data=None, *, other=False, lease=None, expected=200):
        conn = HTTPConnection("127.0.0.1", port, timeout=150)
        try:
            headers = {"Authorization": "Bearer " + (observer if other else owner)}
            if lease is not None:
                headers["X-Ember-Lease"] = lease
            conn.request("GET" if data is None else "POST", path, body=data, headers=headers)
            response = conn.getresponse()
            reply = json.load(response)
            if response.status != expected:
                raise RuntimeError(f"{path} HTTP {response.status} {reply.get('error','')}")
            return reply
        finally:
            conn.close()

    def state():
        return request("/state")

    def require(ok, message):
        if not ok:
            raise RuntimeError(message)

    for _ in range(50):
        if state()["uart"]:
            break
        time.sleep(.1)
    require(state()["uart"], "UART unavailable")
    request("/take", b"")
    lease = state()["lease"]
    require(lease and state()["mine"], "Reservation failed")
    request("/take", b"", other=True)
    require(state()["queue"] == ["Observer"], "Queue failed")
    require(not request("/state", other=True)["lease"], "Lease leaked")
    print("Reserved. Second participant queued.", flush=True)
    result = request("/flash?mode=sram", image, lease=lease)
    print(result["message"], flush=True)
    time.sleep(.35)
    for payload in (b"ember", b"LATCH"):
        offset = state()["cursor"]
        request("/uart", payload, lease=lease)
        data = bytearray()
        deadline = time.monotonic()+3
        while time.monotonic() < deadline and len(data) < len(payload):
            time.sleep(.05)
            reply = request(f"/state?after={offset}", other=True)
            offset = reply["cursor"]
            data.extend(b64decode(reply["serial"], validate=True))
        require(data == payload.swapcase(), f"Unexpected UART reply ({len(data)} bytes)")
        print("UART", payload.decode(), "->", data.decode(), flush=True)
    request("/release", b"", lease=lease)
    second = request("/state", other=True)
    require(second["mine"] and second["lease"] != lease, "Handoff failed")
    request("/release", b"", other=True, lease=second["lease"])
    print("Handoff and release passed.", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--program-sram", required=True, type=Path, metavar="PROBE.fs")
    parser.add_argument("--tty", default="/dev/ttyUSB1")
    args = parser.parse_args()
    owner, observer = (secrets.token_urlsafe(32) for _ in range(2))
    env = dict(os.environ, EMBER_LAB_KEYS=json.dumps({"Probe": owner, "Observer": observer}))
    env.pop("EMBER_LAB_KEYS_FILE", None)
    with subprocess.Popen([sys.executable, "-B", str(Path(__file__).with_name("server.py")),
                           "--port", "0", "--tty", args.tty],
                          env=env, stdout=subprocess.PIPE, text=True) as proc:
        try:
            ready = proc.stdout.readline().strip()
            if not ready.startswith("Ember Lab listening on 127.0.0.1:"):
                raise RuntimeError("Unable to start exclusive board service")
            exercise(int(ready.split(":")[-1]), owner, observer, args.program_sram.read_bytes())
        finally:
            proc.terminate()


if __name__ == "__main__":
    main()
