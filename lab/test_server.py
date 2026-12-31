"""Tests need no loader or device. Run in lab with python3 -m unittest."""
import base64
from concurrent.futures import ThreadPoolExecutor
from unittest.mock import patch
import http.client
import json
import os
from pathlib import Path
import pty
import select
import tempfile
import threading
import time
import unittest

from board import Programmer, UART, validate_fs, crc16, LabError
from server import Bench, Server, read_keys
from provision import provision


def example_fs():
    # Synthetic, never for use on hardware. The entire grid is zeroes.
    header = [b'\xff'*20, b'\xff'*2, bytes.fromhex("a5c3"), bytes.fromhex("060000000000081b"),
              bytes.fromhex("1000000000ae2000"), bytes.fromhex("5100ffffff010203"),
              bytes.fromhex("0b000000"), bytes.fromhex("d200ffff00000000"),
              bytes.fromhex("12000000"), bytes.fromhex("3b80053e")]
    data = b'\xff\xff\x02\x03' + b'\x01'*52
    def frame(prefix):
        return data + crc16(prefix + data).to_bytes(2, "little") + b'\xff'*6
    first = frame(b"".join(header[3:7] + header[8:]))
    tail = [bytes.fromhex("ff"*18 + "3473"), bytes.fromhex("0a00000000000000"),
            b"\xff"*8, bytes.fromhex("08000000"), b"\xff"*8, b"\xff"*2]
    def bits(line):
        return (''.join(f'{b:08b}' for b in line) + '\n').encode()
    return (b'//CheckSum: 0x0000\n//UserCode: 0x00000000\n' +
            b''.join(map(bits, header+[first])) + bits(frame(b'\xff'*6))*1341 +
            b''.join(map(bits, tail)))


class BoardTests(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = Path(d.name)
        self.loader = self.root / "openFPGALoader"
        self.fake('printf "%s\\n" "$@" > "$0.args"')
        self.record = Path(str(self.loader) + ".args")
        self.programmer = Programmer(str(self.loader), allow_flash=True)

    def fake(self, command):
        self.loader.write_text('#!/bin/sh\nset -eu\n' + command + '\n')
        self.loader.chmod(0o700)

    def test_private_profiles(self):
        folder = self.root / "profiles"
        with patch('provision.secrets.token_urlsafe', side_effect=["a"*43, "b"*43]):
            provision(folder, ["Ann", "Bob"])
        keys = read_keys(folder / "keys.json")
        self.assertEqual(keys, {"Ann": "a"*43, "Bob": "b"*43})
        for name in keys:
            profile = folder / f"{name}.lab.json"
            self.assertEqual(profile.stat().st_mode & 0o777, 0o600)
            self.assertEqual(json.loads(profile.read_text()),
                             {"url": "http://127.0.0.1:9173", "token": keys[name]})
        with self.assertRaises(FileExistsError):
            provision(folder, ["Eve"])
        with self.assertRaises(ValueError):
            provision(self.root / "other", ["../escape"])

    def test_keys(self):
        path = self.root / "keys.json"
        path.write_text(json.dumps({"Ann": "k"*36}))
        path.chmod(0o644)
        with self.assertRaises(ValueError):
            read_keys(path)
        path.chmod(0o600)
        self.assertEqual(read_keys(path), {"Ann":"k"*36})
        for bad in ({"Ann":"short"}, {"Ann":"k"*36, "Bob":"k"*36}, {}):
            path.write_text(json.dumps(bad))
            with self.assertRaises(ValueError):
                read_keys(path)

    def test_bitstream(self):
        self.assertEqual(crc16(b'123456789'), 0xbb3d)
        fs = example_fs()
        validate_fs(fs)
        for invalid in (b'', b"not a bitstream", b"1\n"*1000, fs[:-30],
                        fs + b"00000000\n", fs[:301] + b'X' + fs[302:],
                        fs[:1024] + bytes([fs[1024] ^ 1]) + fs[1025:],
                        fs.replace(b'0000100000011011\n', b'0100100000011011\n', 1)):
            with self.assertRaises(LabError):
                self.programmer.run("sram", invalid)
        self.assertFalse(self.record.exists())

    def test_exact_args(self):
        fs = example_fs()
        with self.assertRaises(LabError):
            Programmer(str(self.loader)).run("flash", fs)
        with self.assertRaises(LabError):
            self.programmer.run("other", fs)
        self.assertFalse(self.record.exists())
        for operation, flags in (("reset", ["-r"]), ("flash", ["-f", "design.fs"]),
                                 ("sram", ["design.fs"])):
            self.programmer.run(operation, b"" if operation == "reset" else fs)
            self.assertEqual(self.record.read_text().splitlines(), ["-b", "tangnano20k", *flags])
        self.programmer.run("sram", fs.replace(b"\n",b"\r\n"))
        self.fake('echo disconnected 1>&2; exit 2')
        with self.assertRaisesRegex(LabError, "disconnected"):
            self.programmer.run("reset", b"")

    def test_leases(self):
        clock = [0]
        bench = Bench(UART(None, 115200), self.programmer, clock=lambda:clock[0])
        bench.take("Ann")
        lease = bench.state("Ann", 0)["lease"]
        self.assertIsNone(bench.state("Bob", 0)["lease"])
        clock[0] = 560
        bench.take("Abandoned")
        clock[0] = 590
        for user in ["Bob", "Cara", "Bob", "Dan"]:
            bench.take(user)
        bench.release("Dan", None)
        self.assertEqual(bench.state("Ann", 0)["queue"], ["Bob", "Cara"])
        clock[0] = 600  # Ann observing state doesn't renew control.
        self.assertEqual(bench.state("Ann", 0)["holder"], "Bob")
        with self.assertRaises(LabError):
            bench.operate("Ann", lease, "reset", b"")
        with self.assertRaises(LabError):
            bench.release("Bob", None)
        bench.release("Bob", bench.state("Bob", 0)["lease"])
        bench.release("Cara", bench.state("Cara", 0)["lease"])
        bench.take("Ann")
        with self.assertRaises(LabError):
            bench.operate("Ann", lease, "reset", b"")
        self.assertFalse(self.record.exists())

    def test_abandoned_handoff_and_slow_upload(self):
        clock = [0]
        bench = Bench(UART(None, 115200), self.programmer, clock=lambda: clock[0])
        bench.take("Ann")
        lease = bench.state("Ann", 0)["lease"]
        bench.authorize_upload("Ann", lease)
        bench.take("Bob")
        bench.take("Cara")
        bench.release("Ann", lease)
        self.assertEqual(bench.state("Cara", 0)["holder"], "Bob")
        clock[0] = 20
        bench.state("Cara", 0)
        clock[0] = 31  # Bob never saw his grant.
        self.assertEqual(bench.state("Cara", 0)["holder"], "Cara")
        with self.assertRaises(LabError):
            bench.operate("Ann", lease, "flash", example_fs())
        self.assertFalse(self.record.exists())

    def test_exclusive_flash(self):
        clock = [0]
        started, finish = threading.Event(), threading.Event()
        def blocking(op, data):
            started.set()
            finish.wait(5)
        self.programmer.run = blocking
        bench = Bench(UART(None, 115200), self.programmer, clock=lambda: clock[0])
        bench.take("Ann")
        lease = bench.state("Ann", 0)["lease"]
        worker = threading.Thread(target=bench.operate, args=("Ann",lease,"flash",example_fs()))
        worker.start()
        try:
            self.assertTrue(started.wait(1))
            clock[0] = 660
            bench.take("Bob")
            state = bench.state("Bob", 0)
            self.assertEqual(state["holder"], "Ann")
            self.assertEqual(state["busy"], "flash")
            with self.assertRaises(LabError):
                bench.release("Ann", lease)
            with self.assertRaises(LabError):
                bench.operate("Ann", lease, "reset", b"")
            with self.assertRaises(LabError):
                bench.operate("Bob", lease, "uart", b"x")
        finally:
            finish.set()
            worker.join()
        bench.release("Ann", lease)
        self.assertTrue(bench.state("Bob", 0)["mine"])

    def test_network_and_real_tty(self):
        master, slave = pty.openpty()
        self.addCleanup(os.close, master)
        self.addCleanup(os.close, slave)
        uart = UART(os.ttyname(slave), 115200)
        uart.start()
        self.addCleanup(uart.close)
        preview = self.root / "preview.jpg"
        preview.write_bytes(b'\xff\xd8data\xff\xd9')
        bench = Bench(uart, self.programmer, preview)
        keys = {"Ann":"a"*43, "Bob":"b"*43}
        server = Server(("127.0.0.1", 0), bench, keys)
        self.addCleanup(server.server_close)
        thread = threading.Thread(target=server.serve_forever, args=(0.02,))
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(server.shutdown)

        def req(user="Ann", path="/state?after=0", body=None, lease=None, status=200):
            conn = http.client.HTTPConnection(*server.server_address, timeout=5)
            hdr = {"Authorization":"Bearer "+keys.get(user,"wrong")}
            if lease:
                hdr["X-Ember-Lease"] = lease
            conn.request("GET" if body is None else "POST", path, body, hdr)
            response = conn.getresponse()
            data = response.read()
            conn.close()
            self.assertEqual(response.status, status, data[:200])
            return data if data.startswith(b'\xff') else json.loads(data)

        req("unknown", status=401)
        req("unknown", "/preview.jpg", status=401)
        req(path="/state?after=-2", status=400)
        req(path="/flash?mode=other", body=b"0", status=400)
        req(path="/uart", body=b"no lease", status=403)
        # Two simultaneous operators see exactly one holder. Only that
        # identity sees the lease. The other queues and inherits control.
        ready = threading.Barrier(2)
        def race(user):
            ready.wait(timeout=2)
            req(user, "/take", b"")
        with ThreadPoolExecutor(max_workers=2) as executor:
            list(executor.map(race, keys))
        states = {user:req(user) for user in keys}
        winner = states["Ann"]["holder"]
        loser = "Bob" if winner == "Ann" else "Ann"
        self.assertEqual(states["Bob"]["holder"], winner)
        self.assertEqual(states[winner]["queue"], [loser])
        self.assertTrue(states[winner]["mine"])
        self.assertFalse(states[loser]["mine"])
        self.assertIsNone(states[loser]["lease"])
        req(winner, "/release", b"", states[winner]["lease"])
        self.assertEqual(req(winner)["holder"], loser)
        req(loser, "/release", b"", req(loser)["lease"])
        req("Ann", "/take", b"")
        lease = req()["lease"]
        req("Bob", "/take", b"")
        self.assertEqual(req("Bob")["queue"], ["Bob"])
        req("Bob", "/uart", b"not owner", lease, status=403)
        req("Bob", "/release", b"")
        req("Ann", "/flash", example_fs(), lease)
        self.assertNotIn("-f", self.record.read_text())
        req("Ann", "/flash?mode=flash", example_fs(), lease)
        self.assertIn("-f", self.record.read_text())
        req("Ann", "/reset", b"", lease)
        self.assertIn("-r", self.record.read_text())
        self.assertEqual(req("Bob", "/preview.jpg"), preview.read_bytes())
        os.utime(preview, (0,0))
        req("Ann", "/preview.jpg",status=404)
        self.assertFalse(req()["preview"])
        self.assertTrue(req()["uart"])
        req("Ann", "/uart", b"ping\x00\r\n", lease)
        self.assertTrue(select.select([master], [], [], 2)[0])
        self.assertEqual(os.read(master, 128), b"ping\x00\r\n")
        cursor = req()["cursor"]
        payload = b"pong\x80\x00\n"
        os.write(master, payload)
        for _ in range(100):
            state = req("Bob", f"/state?after={cursor}")
            if state["serial"]:
                break
            time.sleep(.01)
        self.assertEqual(base64.b64decode(state["serial"]), payload)
        self.assertEqual(req(path=f"/state?after={state['cursor']}")["serial"], "")
        self.assertTrue(req(path="/state?after=1")["lost"])
        req("Ann", "/release", b"", lease)
        req("Ann", "/uart", b"late", lease, status=403)


if __name__ == "__main__":
    unittest.main()
