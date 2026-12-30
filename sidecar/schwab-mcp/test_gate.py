"""Tests of gate.py, standard library only, on this machine's loopback:
`python3 -I -S sidecar/schwab-mcp/test_gate.py`. Stand-ins play the helper
and Schwab; the real tunnel is proved on the machine by
tools/schwab-mcp-lock-check.sh."""

import importlib.util
import io
import logging
import os
import socket
import ssl
import sys
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("gate", os.path.join(HERE, "gate.py"))
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

KEY = "k" * 64


def client_hello(name):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    inc, out = ssl.MemoryBIO(), ssl.MemoryBIO()
    obj = ctx.wrap_bio(inc, out, server_hostname=name)
    try:
        obj.do_handshake()
    except ssl.SSLWantReadError:
        pass
    return out.read()


def server(handle):
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    s.listen(8)
    seen = []

    def run():
        while True:
            try:
                c, _ = s.accept()
            except OSError:
                return
            seen.append(handle(c))
            c.close()

    threading.Thread(target=run, daemon=True).start()
    return s, seen


def recv_all(c):
    buf = b""
    c.settimeout(5)
    while True:
        try:
            x = c.recv(65536)
        except socket.timeout:
            break
        if not x:
            break
        buf += x
    return buf


class Pure(unittest.TestCase):
    def head(self, **h):
        base = {"host": gate.IN_HOST, "x-schwab-gate": KEY, "content-length": "2"}
        base.update(h)
        return {k: v for k, v in base.items() if v is not None}

    def test_inbound_needs_the_key_the_host_and_no_origin(self):
        ok = self.head()
        self.assertIsNone(gate.inbound_refusal("POST", "/mcp", ok, KEY))
        self.assertIsNone(gate.inbound_refusal("DELETE", "/mcp", ok, KEY))
        cases = [
            ("POST", "/mcp", self.head(**{"x-schwab-gate": None}), 401),
            ("POST", "/mcp", self.head(**{"x-schwab-gate": "k" * 63}), 401),
            ("POST", "/mcp", self.head(host="172.31.182.2:8781"), 421),
            ("POST", "/mcp", self.head(host="localhost:8781"), 421),
            ("POST", "/mcp", self.head(origin="https://evil.example"), 403),
            ("POST", "/mcp", self.head(**{"transfer-encoding": "chunked"}), 411),
            ("POST", "/mcp", self.head(**{"content-length": "2000000"}), 413),
            ("POST", "/mcp", self.head(**{"content-length": "-1"}), 400),
            ("GET", "/mcp", ok, 405),
            ("PUT", "/mcp", ok, 405),
            ("POST", "/mcp/", ok, 404),
            ("POST", "/other", ok, 404),
        ]
        for m, t, h, code in cases:
            self.assertEqual(gate.inbound_refusal(m, t, h, KEY)[0], code, (m, t, h))
        self.assertEqual(gate.inbound_refusal("POST", "/mcp", ok, "")[0], 401)

    def test_a_head_with_a_repeated_or_folded_header_is_refused(self):
        for raw in [
            b"POST /mcp HTTP/1.1\r\nHost: a\r\nHost: b",
            b"POST /mcp HTTP/1.1\r\nHost: a\r\n folded",
            b"POST /mcp HTTP/1.1\r\nBad Name: a",
            b"POST /mcp\r\nHost: a",
        ]:
            with self.assertRaises(gate.Refused):
                gate.parse_head(raw)
        m, t, h = gate.parse_head(b"POST /mcp HTTP/1.1\r\nHOST: 127.0.0.1:8781\r\nX-Schwab-Gate:  abc ")
        self.assertEqual((m, t, h["host"], h["x-schwab-gate"]), ("POST", "/mcp", "127.0.0.1:8781", "abc"))

    def test_the_key_never_reaches_the_helper(self):
        h = {"host": gate.IN_HOST, "x-schwab-gate": KEY, "connection": "keep-alive",
             "mcp-session-id": "s1", "content-length": "2", "accept": "application/json"}
        out = gate.forwarded_head("POST", h, "172.31.181.3:8000", 2).decode()
        self.assertNotIn(KEY, out)
        self.assertNotIn("keep-alive", out)
        self.assertIn("Host: 172.31.181.3:8000\r\n", out)
        self.assertIn("mcp-session-id: s1\r\n", out)
        self.assertIn("Connection: close\r\n", out)
        self.assertTrue(out.endswith("Content-Length: 2\r\nConnection: close\r\n\r\n"))

    def test_only_a_tunnel_to_schwab_s_api_on_443(self):
        self.assertIsNone(gate.connect_refusal("CONNECT", "api.schwabapi.com:443"))
        self.assertIsNone(gate.connect_refusal("CONNECT", "API.SchwabAPI.com:443"))
        for m, t in [
            ("CONNECT", "api.schwabapi.com:80"),
            ("CONNECT", "example.com:443"),
            ("CONNECT", "api.schwabapi.com.evil.example:443"),
            ("CONNECT", "1.1.1.1:443"),
            ("CONNECT", "[::1]:443"),
            ("CONNECT", "api.schwabapi.com"),
            ("GET", "http://api.schwabapi.com/"),
            ("POST", "api.schwabapi.com:443"),
        ]:
            self.assertIsNotNone(gate.connect_refusal(m, t), (m, t))

    def test_only_a_public_ipv4_address(self):
        for a in ["104.16.1.1", "8.8.8.8"]:
            self.assertTrue(gate.address_ok(a), a)
        for a in ["127.0.0.1", "10.0.0.1", "192.168.1.10", "172.17.0.1", "172.31.181.1",
                  "100.100.1.1", "100.64.0.1", "169.254.169.254", "0.0.0.0", "224.0.0.1",
                  "255.255.255.255", "::1", "2606:4700::1", "not an address"]:
            self.assertFalse(gate.address_ok(a), a)

    def test_the_server_name_is_read_from_a_real_client_hello(self):
        self.assertEqual(gate.sni_of(client_hello("api.schwabapi.com")), "api.schwabapi.com")
        self.assertEqual(gate.sni_of(client_hello("example.com")), "example.com")
        self.assertIsNone(gate.sni_of(b"GET / HTTP/1.1\r\n\r\n"))
        self.assertIsNone(gate.sni_of(b"\x16\x03\x01\x00"))


class Wire(unittest.TestCase):
    def setUp(self):
        def helper(c):
            data = recv_all_head_and_body(c)
            c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            return data

        self.h, self.helper_seen = server(helper)
        self.g = gate.Gate(KEY, "127.0.0.1:%d" % self.h.getsockname()[1])
        self.i = gate.listen("127.0.0.1:0")
        threading.Thread(target=self.g.serve, args=(self.i, self.g.inbound), daemon=True).start()

    def tearDown(self):
        self.h.close()
        self.i.close()

    def ask(self, head):
        c = socket.create_connection(self.i.getsockname(), timeout=5)
        c.sendall(head)
        out = recv_all(c)
        c.close()
        return out

    def test_with_the_key_it_passes_once_without_it_nothing_does(self):
        good = ("POST /mcp HTTP/1.1\r\nHost: %s\r\nX-Schwab-Gate: %s\r\nContent-Length: 2\r\n\r\n{}" % (gate.IN_HOST, KEY)).encode()
        self.assertTrue(self.ask(good).endswith(b"ok"))
        self.assertEqual(len(self.helper_seen), 1)
        self.assertNotIn(KEY.encode(), self.helper_seen[0])
        bad = good.replace(KEY.encode(), b"x" * 64)
        self.assertTrue(self.ask(bad).startswith(b"HTTP/1.1 401"))
        # A second request riding the same connection is never passed on.
        two = good + good
        self.ask(two)
        self.assertEqual(len(self.helper_seen), 2)
        self.assertEqual(self.helper_seen[-1].count(b"POST /mcp"), 1)


class Slots(unittest.TestCase):
    def test_a_helper_holding_every_tunnel_does_not_keep_the_terminal_out(self):
        def helper(c):
            recv_all_head_and_body(c)
            c.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")

        h, _ = server(helper)
        g = gate.Gate(KEY, "127.0.0.1:%d" % h.getsockname()[1])
        i, o = gate.listen("127.0.0.1:0"), gate.listen("127.0.0.1:0")
        threading.Thread(target=g.serve, args=(o, g.outbound), daemon=True).start()
        threading.Thread(target=g.serve, args=(i, g.inbound), daemon=True).start()
        held = [socket.create_connection(o.getsockname(), timeout=5) for _ in range(gate.OUT_MAX + gate.IN_MAX + 4)]
        import time
        time.sleep(0.3)
        c = socket.create_connection(i.getsockname(), timeout=5)
        c.sendall(("POST /mcp HTTP/1.1\r\nHost: %s\r\nX-Schwab-Gate: %s\r\nContent-Length: 2\r\n\r\n{}"
                   % (gate.IN_HOST, KEY)).encode())
        self.assertTrue(recv_all(c).endswith(b"ok"))
        c.close()
        for s in held:
            s.close()
        h.close()
        i.close()
        o.close()


class Log(unittest.TestCase):
    def test_a_refused_tunnel_logs_fixed_words_never_the_target(self):
        out = io.StringIO()
        kept = gate.say
        gate.say = gate.Said(out)
        try:
            s, _ = server(lambda c: recv_all(c))
            g = gate.Gate(KEY, "unused:1", resolver=lambda h, p: ["127.0.0.1"],
                          allow=lambda a: True, schwab_port=s.getsockname()[1])
            o = gate.listen("127.0.0.1:0")
            threading.Thread(target=g.serve, args=(o, g.outbound), daemon=True).start()
            c = socket.create_connection(o.getsockname(), timeout=5)
            c.sendall(b"CONNECT token-ABCDEF0123456789.evil.example:443 HTTP/1.1\r\n\r\n")
            self.assertTrue(recv_all(c).startswith(b"HTTP/1.1 403"))
            c.close()
            s.close()
            o.close()
        finally:
            gate.say = kept
        self.assertIn("a tunnel to another host or port", out.getvalue())
        self.assertNotIn("evil", out.getvalue())
        self.assertNotIn("ABCDEF", out.getvalue())

    def test_at_most_so_many_lines_a_minute_then_a_count(self):
        out, now = io.StringIO(), [0.0]
        say = gate.Said(out, clock=lambda: now[0])
        for _ in range(gate.SAID_PER_MINUTE + 15):
            say("out: refused a tunnel to another host or port")
        self.assertEqual(out.getvalue().count("\n"), gate.SAID_PER_MINUTE)
        now[0] = 61.0
        say("in: refused 401 (no key or the wrong key)")
        lines = out.getvalue().splitlines()
        self.assertEqual(lines[-2], "15 more refusals in the last minute were not written")
        self.assertEqual(lines[-1], "in: refused 401 (no key or the wrong key)")


def recv_all_head_and_body(c):
    c.settimeout(5)
    buf = b""
    while b"\r\n\r\n" not in buf:
        x = c.recv(4096)
        if not x:
            return buf
        buf += x
    head, _, rest = buf.partition(b"\r\n\r\n")
    n = 0
    for line in head.split(b"\r\n"):
        if line.lower().startswith(b"content-length:"):
            n = int(line.split(b":")[1])
    while len(rest) < n:
        rest += c.recv(4096)
    return head + b"\r\n\r\n" + rest


class Tunnel(unittest.TestCase):
    def setUp(self):
        self.s, self.seen = server(lambda c: recv_all(c))
        port = self.s.getsockname()[1]
        self.g = gate.Gate(KEY, "unused:1", resolver=lambda h, p: ["127.0.0.1"],
                           allow=lambda a: a == "127.0.0.1", schwab_port=port)
        self.o = gate.listen("127.0.0.1:0")
        threading.Thread(target=self.g.serve, args=(self.o, self.g.outbound), daemon=True).start()

    def tearDown(self):
        self.s.close()
        self.o.close()

    def tunnel(self, target, name):
        c = socket.create_connection(self.o.getsockname(), timeout=5)
        c.sendall(("CONNECT %s HTTP/1.1\r\nHost: %s\r\n\r\n" % (target, target)).encode())
        first = c.recv(4096)
        if first.startswith(b"HTTP/1.1 200"):
            c.sendall(client_hello(name))
            c.shutdown(socket.SHUT_WR)
        rest = recv_all(c)
        c.close()
        return first + rest

    def test_a_tunnel_opens_to_schwab_with_schwab_s_name_only(self):
        r = self.tunnel("api.schwabapi.com:443", "api.schwabapi.com")
        self.assertTrue(r.startswith(b"HTTP/1.1 200"), r[:40])
        r = self.tunnel("api.schwabapi.com:443", "example.com")
        self.assertTrue(r.startswith(b"HTTP/1.1 200"))
        r = self.tunnel("example.com:443", "example.com")
        self.assertTrue(r.startswith(b"HTTP/1.1 403"), r[:40])
        import time
        time.sleep(0.3)
        self.assertEqual(len(self.seen), 1, "only the tunnel named for Schwab was opened")
        self.assertEqual(gate.sni_of(self.seen[0]), "api.schwabapi.com")


class HelperOutput(unittest.TestCase):
    def setUp(self):
        out, err = sys.stdout, sys.stderr
        s = importlib.util.spec_from_file_location("sitecustomize_t", os.path.join(HERE, "sitecustomize.py"))
        self.m = importlib.util.module_from_spec(s)
        s.loader.exec_module(self.m)
        sys.stdout, sys.stderr = out, err

    def test_a_hash_a_token_and_an_account_number_are_hidden(self):
        h = "A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C6D7E8F90"
        line = ('HTTP Request: GET https://api.schwabapi.com/trader/v1/accounts/%s?fields=positions "HTTP/1.1 401"' % h)
        out = self.m.mask(line)
        self.assertNotIn(h, out)
        self.assertIn("HTTP/1.1 401", out)
        self.assertNotIn("12345678", self.m.mask("account 12345678 refused"))
        self.assertNotIn("I0.b2F1dGgyYmFjaz", self.m.mask("Bearer I0.b2F1dGgyYmFjaz123.@"))
        plain = 'INFO:     172.31.182.2:51234 - "POST /mcp HTTP/1.1" 200 OK'
        self.assertEqual(self.m.mask(plain), plain)

    def test_the_stream_masks_whole_lines(self):
        buf = io.StringIO()
        s = self.m.Masked(buf)
        s.write("token A1B2C3D4E5F6071829")
        s.write("3A4B5C6D7E8F90 end\nnext ")
        s.flush()
        self.assertEqual(buf.getvalue(), "token [hidden] end\nnext ")
        self.assertEqual(logging.getLogger("httpx").level, logging.WARNING)


if __name__ == "__main__":
    unittest.main(verbosity=1)
