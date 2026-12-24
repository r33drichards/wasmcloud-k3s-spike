#!/usr/bin/env python3
"""Deterministic tests: envelope, handshake parse, quiesce/wake cycle
against a fake guest (status server + stdin stop). No network beyond
loopback, no Minecraft client needed."""
import json
import os
import socket
import sys
import tempfile
import threading
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import supervisor as sup


def handshake(next_state, protocol=767):
    body = (sup.write_varint(0) + sup.write_varint(protocol)
            + sup.write_varint(9) + b"localhost"
            + (25565).to_bytes(2, "big") + sup.write_varint(next_state))
    return sup.write_varint(len(body)) + body


FAKE_GUEST = r'''
import socket, sys, threading
port = int(sys.argv[1])
srv = socket.socket(); srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", port)); srv.listen(8)
def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F; n >>= 7
        if n: out.append(b|0x80)
        else: out.append(b); return bytes(out)
def read_packet(c):
    buf = b""
    while True:
        try:
            length, pos = 0, 0
            for i in range(5):
                b = buf[pos]; pos += 1; length |= (b&0x7F) << (7*i)
                if not b & 0x80: break
            else: raise ValueError
            if len(buf) - pos >= length: return buf[:pos+length]
        except (ValueError, IndexError):
            chunk = c.recv(4096)
            if not chunk: return b""
            buf += chunk
def handle(c):
    hs = read_packet(c)
    if not hs: return
    # status request or login: answer status JSON either way (test double)
    status = b'{"version":{"name":"26.4","protocol":767},"players":{"max":20,"online":0},"description":{"text":"fake"}}'
    body = varint(0) + varint(len(status)) + status
    c.sendall(varint(len(body)) + body)
    c.close()
def accept_loop():
    while True:
        c, _ = srv.accept()
        threading.Thread(target=handle, args=(c,), daemon=True).start()
threading.Thread(target=accept_loop, daemon=True).start()
print("fake guest ready", flush=True)
for line in sys.stdin:
    if line.strip() == "save-all flush":
        print("All dimensions are saved", flush=True)
    if line.strip() == "stop":
        print("All dimensions are saved", flush=True)
        print("fake guest stopping", flush=True)
        sys.exit(0)
'''


class EnvelopeTest(unittest.TestCase):
    def test_roundtrip_and_corrupt_and_stale(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "snapshot", "checkpoint.json")
            env = {"magic": sup.MAGIC, "payload_kind": sup.PAYLOAD_KIND, "version": 1, "generation": 3, "saved_at": 1,
                   "clean_shutdown": True, "artifact_sha256": "abc",
                   "level_dat_sha256": None, "status_json": "{}"}
            sup.write_envelope(path, env)
            loaded, reason = sup.load_envelope(path, "abc")
            self.assertEqual(loaded["generation"], 3)
            # artifact changed (deploy) -> cold load
            loaded, reason = sup.load_envelope(path, "different")
            self.assertIsNone(loaded)
            self.assertIn("artifact", reason)
            # corrupt byte -> digest mismatch -> cold load
            with open(path) as f:
                data = json.load(f)
            data["generation"] = 99
            with open(path, "w") as f:
                json.dump(data, f)
            loaded, reason = sup.load_envelope(path, "abc")
            self.assertIsNone(loaded)
            self.assertIn("digest", reason)
            # missing -> cold load, not an error
            loaded, reason = sup.load_envelope(path + ".nope", "abc")
            self.assertIsNone(loaded)


class HandshakeTest(unittest.TestCase):
    def test_parse(self):
        self.assertEqual(sup.parse_handshake(handshake(1)), 1)
        self.assertEqual(sup.parse_handshake(handshake(2)), 2)
        self.assertIsNone(sup.parse_handshake(b"\x00\x00"))
        self.assertIsNone(sup.parse_handshake(b""))


class CycleTest(unittest.TestCase):
    def test_quiesce_sleep_status_wake(self):
        with tempfile.TemporaryDirectory() as d:
            guest_py = os.path.join(d, "fake_guest.py")
            with open(guest_py, "w") as f:
                f.write(FAKE_GUEST)
            public, guest_port = 25599, 25598
            s = sup.Supervisor(
                data_dir=d, public_port=public, guest_port=guest_port,
                idle_secs=2,
                guest_cmd=[sys.executable, guest_py, str(guest_port)],
                wasm_path=None)
            t = threading.Thread(target=s.run, daemon=True)
            t.start()
            # guest boots, login-classified conn proxied, gets status JSON
            deadline = time.time() + 10
            while time.time() < deadline and not s.guest_alive():
                time.sleep(0.1)
            self.assertTrue(s.wait_guest_port(timeout=10))
            with socket.create_connection(("127.0.0.1", public), timeout=5) as c:
                c.sendall(handshake(2))
                pkt = sup.read_packet(c, timeout=5)
                self.assertIn(b'"protocol":767', pkt)
            # idle 2s -> quiesce -> asleep, envelope written clean
            deadline = time.time() + 20
            while time.time() < deadline and s.state != "asleep":
                time.sleep(0.2)
            self.assertEqual(s.state, "asleep")
            self.assertFalse(s.guest_alive())
            env, reason = sup.load_envelope(s.envelope_path, None)
            self.assertIsNotNone(env, reason)
            self.assertTrue(env["clean_shutdown"])
            self.assertEqual(env["generation"], 1)
            # status ping while asleep: answered locally, guest stays down
            with socket.create_connection(("127.0.0.1", public), timeout=5) as c:
                c.sendall(handshake(1))
                c.sendall(sup.write_varint(1) + sup.write_varint(0))
                pkt = sup.read_packet(c, timeout=5)
                self.assertIn(b"fake", pkt)  # cached guest status
            self.assertFalse(s.guest_alive())
            # login while asleep: wakes guest, held conn proxied
            with socket.create_connection(("127.0.0.1", public), timeout=15) as c:
                c.sendall(handshake(2))
                pkt = sup.read_packet(c, timeout=15)
                self.assertIn(b'"protocol":767', pkt)
            self.assertTrue(s.guest_alive())
            s.console("stop")


if __name__ == "__main__":
    unittest.main(verbosity=2)
