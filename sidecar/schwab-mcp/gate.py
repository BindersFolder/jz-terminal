"""The Schwab helper's gate: its one way in and its one way out.

In: the terminal's requests, published on 127.0.0.1:8781 on this machine,
passed to the helper's port on its own network only with the terminal's key
(header X-Schwab-Gate), Host 127.0.0.1:8781, no Origin, POST or DELETE to
/mcp, a Content-Length body of at most 1 MB, and one request a connection.

Out: an HTTP CONNECT proxy on the helper's network that opens a tunnel to
api.schwabapi.com:443 and nowhere else: the name resolved here, only a
public IPv4 address used, and the tunnel's TLS server name checked.

Standard library only; run as `python3 -I -S gate.py --in ... --out ...
--helper ... --key ...`.
"""

import argparse
import hmac
import ipaddress
import socket
import sys
import threading
import time

SCHWAB = "api.schwabapi.com"
SCHWAB_PORT = 443
IN_HOST = "127.0.0.1:8781"
KEY_HEADER = "x-schwab-gate"
HEAD_MAX = 16 * 1024
BODY_MAX = 1024 * 1024
RECORD_MAX = 16 * 1024 + 2048
# Each side its own slots: a helper that holds every tunnel open cannot
# keep the terminal's requests out.
IN_MAX = 16
OUT_MAX = 16
TIMEOUT = 60.0
# Refusals written to the log in a minute; past that, one line says how
# many more there were.
SAID_PER_MINUTE = 20
TOKEN = set("!#$%&'*+-.^_`|~0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ")


class Refused(Exception):
    def __init__(self, status, words):
        super().__init__(words)
        self.status = status
        self.words = words


class Said:
    """The gate's log: fixed lines only (never a word the other side
    chose), at most SAID_PER_MINUTE a minute."""

    def __init__(self, out=None, clock=time.monotonic):
        self.out = out
        self.clock = clock
        self.lock = threading.Lock()
        self.start = clock()
        self.count = 0
        self.dropped = 0

    def __call__(self, line):
        with self.lock:
            now = self.clock()
            if now - self.start >= 60:
                if self.dropped:
                    self._write("%d more refusals in the last minute were not written" % self.dropped)
                self.start, self.count, self.dropped = now, 0, 0
            if self.count >= SAID_PER_MINUTE:
                self.dropped += 1
                return
            self.count += 1
            self._write(line)

    def _write(self, line):
        print(line[:200], file=self.out or sys.stderr, flush=True)


say = Said()


def parse_head(raw):
    """(method, target, headers) of a request head; headers by lower-case
    name, a repeated name refused."""
    try:
        text = raw.decode("latin-1")
    except Exception:
        raise Refused(400, "not a request")
    lines = text.split("\r\n")
    parts = lines[0].split(" ")
    if len(parts) != 3 or parts[2] not in ("HTTP/1.1", "HTTP/1.0"):
        raise Refused(400, "not a request line")
    headers = {}
    for line in lines[1:]:
        if not line:
            continue
        if line[0] in " \t" or ":" not in line:
            raise Refused(400, "a header could not be read")
        name, value = line.split(":", 1)
        if not name or any(c not in TOKEN for c in name):
            raise Refused(400, "a header name could not be read")
        name = name.lower()
        if name in headers:
            raise Refused(400, "a header came twice")
        headers[name] = value.strip(" \t")
    return parts[0], parts[1], headers


def inbound_refusal(method, target, headers, key):
    """None when a request to the helper may pass, else (status, words)."""
    if method not in ("POST", "DELETE"):
        return 405, "only POST and DELETE"
    if target != "/mcp":
        return 404, "only /mcp"
    if headers.get("host") != IN_HOST:
        return 421, "wrong Host"
    if "origin" in headers:
        return 403, "a request from a web page"
    if "transfer-encoding" in headers:
        return 411, "a body needs a Content-Length"
    given = headers.get(KEY_HEADER, "")
    if not key or not hmac.compare_digest(given.encode("latin-1"), key.encode("latin-1")):
        return 401, "no key or the wrong key"
    length = headers.get("content-length", "0")
    if not length.isdigit() or len(length) > 8:
        return 400, "a Content-Length that is not a number"
    if int(length) > BODY_MAX:
        return 413, "a body over 1 MB"
    return None


def forwarded_head(method, headers, helper, length):
    """The request as the helper gets it: the key and the hop headers gone,
    its own Host, one request on the connection."""
    drop = {"host", "connection", "keep-alive", "proxy-connection", "te", "upgrade",
            "content-length", "trailer", KEY_HEADER}
    lines = ["%s /mcp HTTP/1.1" % method, "Host: %s" % helper]
    for name, value in headers.items():
        if name not in drop:
            lines.append("%s: %s" % (name, value))
    lines.append("Content-Length: %d" % length)
    lines.append("Connection: close")
    return ("\r\n".join(lines) + "\r\n\r\n").encode("latin-1")


def connect_refusal(method, target):
    """None when a tunnel may be opened: CONNECT api.schwabapi.com:443 only."""
    if method != "CONNECT":
        return 405, "only CONNECT"
    host, _, port = target.rpartition(":")
    if host.lower() != SCHWAB or port != str(SCHWAB_PORT):
        return 403, "only %s:%d" % (SCHWAB, SCHWAB_PORT)
    return None


def address_ok(ip):
    """A public IPv4 address: never this machine, the home network, the
    tailnet (100.64.0.0/10), a link-local or a reserved one."""
    try:
        a = ipaddress.ip_address(ip)
    except ValueError:
        return False
    return a.version == 4 and a.is_global and not a.is_multicast


def resolve(host, port):
    return [i[4][0] for i in socket.getaddrinfo(host, port, socket.AF_INET, socket.SOCK_STREAM)]


def sni_of(record):
    """The server name in a TLS ClientHello record, or None."""
    try:
        if len(record) < 5 or record[0] != 22:
            return None
        n = int.from_bytes(record[3:5], "big")
        body = record[5:5 + n]
        if len(body) < n or body[0] != 1:
            return None
        hs = int.from_bytes(body[1:4], "big")
        h = body[4:4 + hs]
        if len(h) < hs:
            return None
        i = 2 + 32
        i += 1 + h[i]
        i += 2 + int.from_bytes(h[i:i + 2], "big")
        i += 1 + h[i]
        end = i + 2 + int.from_bytes(h[i:i + 2], "big")
        i += 2
        names = []
        while i + 4 <= end:
            kind = int.from_bytes(h[i:i + 2], "big")
            size = int.from_bytes(h[i + 2:i + 4], "big")
            data = h[i + 4:i + 4 + size]
            i += 4 + size
            if kind == 0:
                j = 2
                while j + 3 <= len(data):
                    nt = data[j]
                    nl = int.from_bytes(data[j + 1:j + 3], "big")
                    if nt == 0:
                        names.append(data[j + 3:j + 3 + nl].decode("ascii"))
                    j += 3 + nl
        return names[0].lower() if len(names) == 1 else None
    except Exception:
        return None


def read_head(conn):
    buf = b""
    while b"\r\n\r\n" not in buf:
        chunk = conn.recv(4096)
        if not chunk:
            raise Refused(400, "the request ended early")
        buf += chunk
        if len(buf) > HEAD_MAX:
            raise Refused(431, "a request head over 16 KB")
    head, _, rest = buf.partition(b"\r\n\r\n")
    return head, rest


def read_exact(conn, n, have=b""):
    buf = have
    while len(buf) < n:
        chunk = conn.recv(min(65536, n - len(buf)))
        if not chunk:
            raise Refused(400, "the request ended early")
        buf += chunk
    return buf


def answer(conn, status, words):
    body = (words + "\n").encode("latin-1", "replace")
    conn.sendall(b"HTTP/1.1 %d %s\r\nContent-Type: text/plain\r\nContent-Length: %d\r\nConnection: close\r\n\r\n"
                 % (status, words.encode("latin-1", "replace")[:60], len(body)) + body)


def pipe(src, dst):
    try:
        while True:
            chunk = src.recv(65536)
            if not chunk:
                break
            dst.sendall(chunk)
    except OSError:
        pass
    finally:
        for s in (dst,):
            try:
                s.shutdown(socket.SHUT_WR)
            except OSError:
                pass


class Gate:
    def __init__(self, key, helper, resolver=resolve, allow=address_ok, schwab_port=SCHWAB_PORT):
        self.key = key
        self.helper = helper
        self.resolver = resolver
        self.allow = allow
        self.schwab_port = schwab_port
        self.slots_in = threading.BoundedSemaphore(IN_MAX)
        self.slots_out = threading.BoundedSemaphore(OUT_MAX)

    def inbound(self, conn):
        try:
            head, rest = read_head(conn)
            method, target, headers = parse_head(head)
            why = inbound_refusal(method, target, headers, self.key)
            if why:
                raise Refused(*why)
            length = int(headers.get("content-length", "0"))
            body = read_exact(conn, length, rest)[:length]
            host, port = self.helper.rsplit(":", 1)
            up = socket.create_connection((host, int(port)), timeout=10)
            up.settimeout(TIMEOUT)
            try:
                up.sendall(forwarded_head(method, headers, self.helper, length) + body)
                pipe(up, conn)
            finally:
                up.close()
        except Refused as r:
            say("in: refused %d (%s)" % (r.status, r.words))
            try:
                answer(conn, r.status, r.words)
            except OSError:
                pass
        except OSError:
            say("in: the helper could not be reached or the connection broke")
            try:
                answer(conn, 502, "the helper did not answer")
            except OSError:
                pass

    def outbound(self, conn):
        try:
            head, rest = read_head(conn)
            method, target, _ = parse_head(head)
            why = connect_refusal(method, target)
            if why:
                say("out: refused %s" % ("a request that is not CONNECT" if why[0] == 405
                                         else "a tunnel to another host or port"))
                raise Refused(*why)
            addresses = [a for a in self.resolver(SCHWAB, self.schwab_port) if self.allow(a)]
            if not addresses:
                raise Refused(502, "no public address for %s" % SCHWAB)
            conn.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
            first = read_exact(conn, 5, rest)
            n = int.from_bytes(first[3:5], "big")
            if n > RECORD_MAX:
                raise Refused(0, "a first TLS record too long")
            first = read_exact(conn, 5 + n, first)
            if sni_of(first[:5 + n]) != SCHWAB:
                say("out: refused a tunnel whose TLS server name is not %s" % SCHWAB)
                return
            up = socket.create_connection((addresses[0], self.schwab_port), timeout=10)
            up.settimeout(TIMEOUT)
            try:
                up.sendall(first)
                t = threading.Thread(target=pipe, args=(conn, up), daemon=True)
                t.start()
                pipe(up, conn)
                t.join(TIMEOUT)
            finally:
                up.close()
        except Refused as r:
            if r.status:
                try:
                    answer(conn, r.status, r.words)
                except OSError:
                    pass
        except OSError:
            pass

    def serve(self, sock, handler):
        slots = self.slots_in if handler == self.inbound else self.slots_out
        while True:
            conn, _ = sock.accept()
            if not slots.acquire(blocking=False):
                conn.close()
                continue
            threading.Thread(target=self._one, args=(conn, handler, slots), daemon=True).start()

    def _one(self, conn, handler, slots):
        try:
            conn.settimeout(TIMEOUT)
            handler(conn)
        finally:
            try:
                conn.close()
            finally:
                slots.release()


def listen(address):
    host, port = address.rsplit(":", 1)
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind((host, int(port)))
    s.listen(64)
    return s


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--in", dest="inside", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--helper", required=True)
    p.add_argument("--key", required=True)
    a = p.parse_args()
    try:
        with open(a.key, encoding="ascii") as f:
            key = f.read().strip()
    except OSError:
        say("the key file could not be read")
        return 1
    if len(key) < 32:
        say("the key file holds no key")
        return 1
    g = Gate(key, a.helper)
    i, o = listen(a.inside), listen(a.out)
    say("gate: in on %s, out on %s, to the helper at %s" % (a.inside, a.out, a.helper))
    threading.Thread(target=g.serve, args=(o, g.outbound), daemon=True).start()
    g.serve(i, g.inbound)
    return 0


if __name__ == "__main__":
    sys.exit(main())
