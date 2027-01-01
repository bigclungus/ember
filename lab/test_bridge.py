"""Outbound host protocol tests. No network, serial port or programmer required."""
import base64
import hashlib
import json
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import MagicMock, patch

import bridge
from board import UART
from server import Bench


def job(path, user="Ada", lease=None, body=b"", identifier="req-1"):
    return dict(id=identifier, user=user, path=path, lease=lease,
                body=base64.b64encode(body).decode("ascii"))


def decode(reply):
    return json.loads(base64.b64decode(reply["body"], validate=True))


class BridgeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.preview = Path(self.temp.name) / "preview.jpg"
        self.programmer = MagicMock(allow_flash=False)
        self.bench = Bench(UART(None, 115200), self.programmer, self.preview)

    def request(self, path, user="Ada", lease=None, body=b"", expected=200):
        reply = bridge.handle(self.bench, job(path, user, lease, body))
        self.assertEqual(reply["id"], "req-1")
        self.assertEqual(reply["status"], expected)
        return decode(reply)

    def test_key_and_fingerprint(self):
        key = bridge.host_key(None)
        self.assertRegex(key, r"^[a-f0-9]{64}$")
        self.assertEqual(bridge.fingerprint(key), hashlib.sha256(key.encode("ascii")).hexdigest())
        path = Path(self.temp.name) / "host.key"
        path.write_text(key + "\n")
        path.chmod(0o600)
        self.assertEqual(bridge.host_key(path), key)
        link = path.with_suffix(".link")
        link.symlink_to(path)
        with self.assertRaises(OSError):
            bridge.host_key(link)
        path.chmod(0o644)
        with self.assertRaises(ValueError):
            bridge.host_key(path)
        path.chmod(0o600)
        path.write_text("invalid")
        with self.assertRaises(ValueError):
            bridge.host_key(path)

    def test_trusted_endpoint_only_and_no_post_retry(self):
        for url in ["http://example.com", "https://person@host", "https://host/?token",
                    "https://host/path#other", "https://host/path/../elsewhere"]:
            with self.assertRaises(ValueError):
                bridge.Relay(url, "a" * 64)
        relay = bridge.Relay("https://example.com/board/", "a" * 64)
        with patch("bridge.http.client.HTTPSConnection") as https:
            conn = https.return_value
            response = conn.getresponse.return_value.__enter__.return_value
            response.status = 307
            with self.assertRaises(OSError):
                relay.poll()
            conn.request.assert_called_once_with("POST", "/board/bridge/poll",
                                                 body=b"", headers=relay.headers)
            conn.close.assert_called_once()
            response.status, response.read.return_value = 204, b""
            self.assertIsNone(relay.poll())
            response.status, response.read.return_value = 200, json.dumps(job("/take")).encode()
            self.assertEqual(relay.poll(), job("/take"))
            result = bridge.handle(self.bench, job("/take"))
            response.status, response.read.return_value = 204, b""
            relay.result(result)
            args = conn.request.call_args
            self.assertEqual(args.args, ("POST", "/board/bridge/result"))
            self.assertEqual(json.loads(args.kwargs["body"]), result)
            self.assertEqual(args.kwargs["headers"]["Authorization"], "Bearer " + "a" * 64)

    def test_idle_worker_reconnects_before_sending_a_result(self):
        relay = bridge.Relay("https://example.com/board", "a" * 64)
        cold, fresh = MagicMock(), MagicMock()
        for conn in (cold, fresh):
            response = conn.getresponse.return_value.__enter__.return_value
            response.status, response.read.return_value = 204, b""
        with patch("bridge.http.client.HTTPSConnection", side_effect=[cold, fresh]), \
                patch("bridge.time.monotonic") as clock:
            clock.return_value = 0
            relay.result({"id": "first"})
            clock.return_value = 0.2
            relay.result({"id": "continuous"})
            self.assertEqual(cold.request.call_count, 2)
            cold.close.assert_not_called()
            clock.return_value = 130
            relay.result({"id": "after-idle"})
            cold.close.assert_called_once()
            self.assertEqual(cold.request.call_count, 2)
            self.assertEqual(fresh.request.call_count, 1)
            self.assertEqual(json.loads(fresh.request.call_args.kwargs["body"])["id"], "after-idle")

    def test_shared_policy_and_binary_transport(self):
        self.request("/take")
        lease = self.request("/state?after=1")["lease"]
        self.assertTrue(lease)
        self.request("/take", "Jo")
        self.assertIsNone(self.request("/state", "Jo")["lease"])
        self.request("/flash?mode=sram", "Jo", lease, b"image", 403)
        self.programmer.run.assert_not_called()
        self.request("/flash?mode=sram", lease=lease, body=b"fs\x00\xff")
        self.programmer.run.assert_called_once_with("sram", b"fs\x00\xff")
        self.bench.uart.send = MagicMock()
        self.request("/uart", lease=lease, body=b"\xff\x00\r\n")
        self.bench.uart.send.assert_called_once_with(b"\xff\x00\r\n")
        self.preview.write_bytes(b"\xff\xd8image\xff\xd9")
        reply = bridge.handle(self.bench, job("/preview.jpg", "Jo"))
        self.assertEqual(base64.b64decode(reply["body"]), self.preview.read_bytes())
        self.request("/release", lease=lease)
        self.assertTrue(self.request("/state", "Jo")["mine"])
        self.request("/reset", lease=lease, expected=403)

    def test_invalid_or_oversize_jobs_are_rejected(self):
        self.request("/take")
        lease = self.request("/state")["lease"]
        self.request("/uart", lease=lease, body=bytes(1048577), expected=413)
        self.request("/take", body=b"unexpected", expected=413)
        self.request("/state", body=b"unexpected", expected=400)
        self.request("/flash?mode=custom", lease=lease, body=b"file", expected=400)
        for args in [dict(user=""), dict(lease=123), dict(body="*"), dict(path=None)]:
            request = job("/reset", lease=lease)
            request.update(args)
            self.assertEqual(bridge.handle(self.bench, request)["status"], 400)
        self.programmer.run.assert_not_called()

    def test_one_delivery_and_responsive_queue_during_programming(self):
        self.request("/take")
        lease = self.request("/state")["lease"]
        started, done = threading.Event(), threading.Event()
        rows = {}

        def program(*_):
            started.set()
            done.wait(4)

        def poll():
            flash = job("/flash", lease=lease, body=b"fs", identifier="flash")
            yield flash
            self.assertTrue(started.wait(2))
            yield job("/take", user="Jo", identifier="queue")
            yield flash
            yield job("/state", user="Jo", identifier="state")
            self.assertTrue(done.wait(2))
            raise KeyboardInterrupt

        def result(row):
            rows[row["id"]] = decode(row)
            if "state" in rows and "queue" in rows:
                done.set()

        self.programmer.run.side_effect = program
        relay = MagicMock()
        relay.poll.side_effect = poll()
        relay.result.side_effect = result
        with self.assertRaises(KeyboardInterrupt):
            bridge.run(self.bench, relay)
        self.assertEqual(rows["state"]["busy"], "sram")
        self.assertEqual(rows["queue"]["message"], "Joined the queue")
        self.assertEqual(rows["flash"]["message"], "Programmed SRAM")
        self.programmer.run.assert_called_once_with("sram", b"fs")
        self.assertEqual(relay.result.call_count, 3)


if __name__ == "__main__":
    unittest.main()
