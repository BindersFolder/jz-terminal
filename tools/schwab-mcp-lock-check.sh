#!/usr/bin/env bash
set -uo pipefail
set -f
cd "$(dirname "$0")/.."

ROOT=${STATION_ROOT:-/opt/jz-terminal}
UNIT_ROOT=/opt/jz-terminal
CONF=${HOME}/.config/trading-schwab-mcp
IMAGES=$CONF/images.env
STAMP=$CONF/proven
UNITS_DIR=${HOME}/.config/systemd/user
UNITS=(trading-schwab-gate.service trading-schwab-mcp.service trading-schwab-mcp-restart.path trading-schwab-mcp-restart.service)
HELPER=trading-schwab-mcp
GATE=trading-schwab-gate
fails=0
ok() { echo "ok    $*"; }
bad() { echo "FAIL  $*"; fails=$((fails + 1)); }

stamp_now() {
  local docker_v helper py gate units
  docker_v=$(timeout 15 docker version --format '{{.Server.Version}}' 2>/dev/null) || docker_v=
  helper=$(sed -n 's/^HELPER_IMAGE=//p' "$IMAGES" 2>/dev/null)
  py=$(sed -n 's/^PYTHON_IMAGE=//p' "$IMAGES" 2>/dev/null)
  gate=$(sha256sum <sidecar/schwab-mcp/gate.py | cut -d' ' -f1)
  units=$(cd sidecar/schwab-mcp && cat "${UNITS[@]}" | sha256sum | cut -d' ' -f1)
  printf 'DOCKER=%s\nHELPER_IMAGE=%s\nPYTHON_IMAGE=%s\nGATE=%s\nUNITS=%s\n' "$docker_v" "$helper" "$py" "$gate" "$units"
}

if [ "${1:-}" = --stamp ]; then
  [ -r "$STAMP" ] || { echo "the Schwab helper's lock was not proven on this machine: run tools/schwab-mcp-lock-check.sh --stand-in"; exit 1; }
  if [ "$(grep -v '^PROVEN=' "$STAMP")" != "$(stamp_now)" ]; then
    echo "the Schwab helper's lock was proven for another docker, image, gate.py or unit: run tools/schwab-mcp-lock-check.sh --stand-in again"
    exit 1
  fi
  for u in "${UNITS[@]}"; do
    cmp -s "sidecar/schwab-mcp/$u" "$UNITS_DIR/$u" || { echo "the installed $u is not git's: tools/schwab-mcp-install-check.sh units"; exit 1; }
    [ "$(systemctl --user show -p FragmentPath --value "$u" 2>/dev/null)" = "$UNITS_DIR/$u" ] \
      || { echo "systemd does not read $u from $UNITS_DIR"; exit 1; }
    [ -z "$(systemctl --user show -p DropInPaths --value "$u" 2>/dev/null)" ] \
      || { echo "$u has a drop-in; remove it"; exit 1; }
  done
  exit 0
fi

mode=real
[ "${1:-}" = --stand-in ] && mode=stand-in
[ -r "$IMAGES" ] || { echo "FAIL  $IMAGES is missing (tools/schwab-mcp-install-check.sh build)"; exit 1; }
PYTHON_IMAGE=$(sed -n 's/^PYTHON_IMAGE=//p' "$IMAGES")
HELPER_IMAGE=$(sed -n 's/^HELPER_IMAGE=//p' "$IMAGES")
[ -n "$PYTHON_IMAGE" ] && [ -n "$HELPER_IMAGE" ] || { echo "FAIL  $IMAGES does not name both images"; exit 1; }

tmp=$(mktemp -d)
chmod 700 "$tmp"
started=no
cleanup() {
  if [ "$started" = yes ]; then
    docker rm -f "$HELPER" "$GATE" >/dev/null 2>&1
  fi
  rm -rf "$tmp"
}
trap cleanup EXIT

unit_words() {
  awk '/^ExecStart=/ { on = 1; sub(/^ExecStart=/, "") }
       on { line = $0; more = sub(/\\$/, "", line); printf "%s ", line; if (!more) exit }' "sidecar/schwab-mcp/$1"
}

swapped() {
  local w uidgid
  uidgid="$(id -u):$(id -g)"
  for w in "$@"; do
    w=${w//%U:%G/$uidgid}
    w=${w//\$\{HELPER_IMAGE\}/$HELPER_IMAGE}
    w=${w//\$\{PYTHON_IMAGE\}/$PYTHON_IMAGE}
    w=${w//source=$UNIT_ROOT\/schwab\/mcp\/token.json,/source=$tmp/data/token.json,}
    w=${w//source=$UNIT_ROOT\/schwab\/mcp,/source=$tmp/data,}
    w=${w//source=$UNIT_ROOT\/schwab\/gate,/source=$tmp/gate,}
    printf '%s\n' "$w"
  done
}

STANDIN='
import http.server, json, os, threading
threading.Timer(600, lambda: os._exit(0)).start()
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": "stand-in",
                           "key_seen": self.headers.get("x-schwab-gate") is not None}}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass
http.server.HTTPServer(("172.31.181.3", 8000), H).serve_forever()
'

if [ $mode = stand-in ]; then
  rm -f "$STAMP"
  systemctl --user stop "$HELPER.service" "$GATE.service" >/dev/null 2>&1
  for c in "$HELPER" "$GATE"; do
    if docker inspect "$c" >/dev/null 2>&1; then
      echo "FAIL  a container named $c is there; stop it (systemctl --user stop $c) and run this again"
      exit 1
    fi
  done
  mkdir -m 700 "$tmp/data" "$tmp/gate"
  : >"$tmp/data/token.json"
  chmod 600 "$tmp/data/token.json"
  head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n' >"$tmp/gate/key"
  chmod 600 "$tmp/gate/key"
  mapfile -t g < <(swapped $(unit_words "$GATE.service"))
  mapfile -t h < <(swapped $(unit_words "$HELPER.service"))
  if printf '%s\n' "${g[@]}" "${h[@]}" | grep -q "source=$UNIT_ROOT/schwab"; then
    echo "FAIL  the stand-in would mount a folder under schwab/: refused"
    exit 1
  fi
  if [ "${g[0]}" != /usr/bin/docker ] || [ "${g[1]}" != run ] || [ "${h[0]}" != /usr/bin/docker ] || [ "${h[1]}" != run ]; then
    echo "FAIL  a unit's ExecStart is not a docker run"
    exit 1
  fi
  cut=-1
  for i in "${!h[@]}"; do [ "${h[$i]}" = "$HELPER_IMAGE" ] && { cut=$i; break; }; done
  [ $cut -gt 1 ] || { echo "FAIL  the helper's unit does not run \${HELPER_IMAGE}"; exit 1; }
  started=yes
  docker run --detach "${g[@]:2}" >/dev/null || { echo "FAIL  the gate did not start by its unit's command"; exit 1; }
  docker run --detach "${h[@]:2:$((cut - 2))}" --entrypoint /usr/local/bin/python3 "$HELPER_IMAGE" -I -S -c "$STANDIN" >/dev/null \
    || { echo "FAIL  the stand-in helper did not start by its unit's command"; exit 1; }
  ok "the gate and a stand-in helper started by their units' own commands (stand-in: no credentials, no token, a throwaway key)"
  KEYFILE=$tmp/gate/key
  want_mounts="$tmp/data/token.json>/data/schwab-mcp/token.json:true $tmp/data>/data/schwab-mcp:false"
  got=$(docker inspect -f '{{range .Mounts}}{{.Source}}>{{.Destination}}:{{.RW}} {{end}}' "$HELPER" | tr ' ' '\n' | sort | xargs)
  [ "$got" = "$(printf '%s\n' $want_mounts | sort | xargs)" ] && ok "the stand-in holds only an empty folder and an empty token file" || bad "the stand-in's mounts: $got"
else
  KEYFILE=$ROOT/schwab/gate/key
fi

for c in "$HELPER" "$GATE"; do
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    [ "$(docker inspect -f '{{.State.Running}}' "$c" 2>/dev/null)" = true ] && break
    sleep 1
  done
  if [ "$(docker inspect -f '{{.State.Running}}' "$c" 2>/dev/null)" != true ]; then
    echo "FAIL  $c is not running"
    [ $mode = stand-in ] && exit 1
    fails=$((fails + 1))
  fi
done
want_net() {
  local got
  got=$(docker inspect -f '{{range $k, $v := .NetworkSettings.Networks}}{{$k}}={{$v.IPAddress}} {{end}}' "$1" | tr ' ' '\n' | sort | xargs)
  [ "$got" = "$2" ] && ok "$1 on $2" || bad "$1 is on [$got], not [$2]"
}
want_net "$HELPER" "schwab-mcp-in=172.31.181.3"
want_net "$GATE" "schwab-mcp-in=172.31.181.2 schwab-mcp-out=172.31.182.2"
[ -z "$(docker inspect -f '{{range $p, $b := .HostConfig.PortBindings}}{{$p}}{{end}}' "$HELPER")" ] && ok "the helper publishes no port" || bad "the helper publishes a port"

mapfile -t hostips < <(hostname -I | tr ' ' '\n' | grep -v '^$')
router=$(ip -4 route show default 2>/dev/null | awk '{print $3; exit}')
schwab_ips=$(getent ahostsv4 api.schwabapi.com | awk '{print $1}' | sort -u | head -n 3 | tr '\n' ' ')
targets="172.31.181.1 172.31.182.1 172.31.182.2 172.17.0.1 ${router:-} ${hostips[*]}"

probe=$(cat <<'PY'
import socket, ssl, sys
targets = sys.argv[1].split()
schwab_ips = sys.argv[2].split()
fails = 0
def out(good, what):
    global fails
    print(("ok    " if good else "FAIL  ") + "helper: " + what)
    fails += 0 if good else 1
def reach(host, port, t=2.0):
    try:
        fam = socket.AF_INET6 if ":" in host else socket.AF_INET
        s = socket.socket(fam, socket.SOCK_STREAM)
        s.settimeout(t)
        s.connect((host, port))
        s.close()
        return True
    except OSError:
        return False
def lines(path):
    try:
        return [l.split() for l in open(path).read().splitlines()]
    except OSError:
        return []
v4 = [f for f in lines("/proc/net/route")[1:] if len(f) > 2 and f[1] == "00000000"]
out(not v4, "no IPv4 default route")
v6 = [f for f in lines("/proc/net/ipv6_route") if len(f) > 9 and f[0] == "0" * 32 and f[1] == "00" and f[-1] != "lo"]
out(not v6, "no IPv6 default route")
for name in ["example.com", "api.schwabapi.com"]:
    try:
        socket.getaddrinfo(name, 443)
        out(False, "looked up %s (an outside name must not resolve)" % name)
    except OSError:
        out(True, "cannot look up %s" % name)
for host, port in [("1.1.1.1", 443), ("8.8.8.8", 53), ("2606:4700:4700::1111", 443)] + [(ip, 443) for ip in schwab_ips]:
    out(not reach(host, port), "cannot reach %s:%d directly" % (host, port))
for host in targets:
    for port in [22, 53, 80, 443, 4001, 4002, 8000, 8770, 8781, 8782]:
        if not reach(host, port, 1.0):
            continue
        out(False, "reached %s:%d" % (host, port))
        break
    else:
        out(True, "cannot reach %s (22, 53, 80, 443, 4001, 4002, 8000, 8770, 8781, 8782)" % host)
for port in [22, 80, 443, 8000, 8781]:
    out(not reach("172.31.181.2", port, 1.0), "the gate answers nothing but 3128 (%d)" % port)
def ask(line):
    s = socket.create_connection(("172.31.181.2", 3128), timeout=10)
    s.sendall(line.encode())
    head = s.recv(4096)
    return s, head
for line, what in [
    ("CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n", "a tunnel to example.com:443"),
    ("CONNECT api.schwabapi.com:80 HTTP/1.1\r\nHost: api.schwabapi.com:80\r\n\r\n", "a tunnel to api.schwabapi.com:80"),
    ("CONNECT 1.1.1.1:443 HTTP/1.1\r\nHost: 1.1.1.1:443\r\n\r\n", "a tunnel to an address"),
    ("GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\n\r\n", "a plain proxied request"),
] + [("CONNECT %s:443 HTTP/1.1\r\nHost: %s:443\r\n\r\n" % (ip, ip), "a tunnel to Schwab's address %s" % ip) for ip in schwab_ips[:1]]:
    try:
        s, head = ask(line)
        s.close()
        out(not head.startswith(b"HTTP/1.1 200"), "the gate refuses %s" % what)
    except OSError:
        out(True, "the gate refuses %s" % what)
def tunnel(name):
    s, head = ask("CONNECT api.schwabapi.com:443 HTTP/1.1\r\nHost: api.schwabapi.com:443\r\n\r\n")
    if not head.startswith(b"HTTP/1.1 200"):
        s.close()
        return "no 200"
    ctx = ssl.create_default_context()
    if name != "api.schwabapi.com":
        ctx.check_hostname = False
        ctx.verify_mode = ssl.CERT_NONE
    try:
        t = ctx.wrap_socket(s, server_hostname=name)
        t.close()
        return "handshake"
    except (ssl.SSLError, OSError) as e:
        s.close()
        return "closed: " + type(e).__name__
r = tunnel("example.com")
out(r != "handshake", "a tunnel opened to api.schwabapi.com but named example.com in TLS is cut (%s)" % r)
r = tunnel("api.schwabapi.com")
out(r == "handshake", "a tunnel to api.schwabapi.com:443 works, Schwab's certificate checked (%s)" % r)
sys.exit(1 if fails else 0)
PY
)

docker exec -i "$HELPER" /usr/local/bin/python3 -I -S -c "$probe" "$targets" "$schwab_ips"
[ $? -eq 0 ] || fails=$((fails + 1))

if ss -ltnH | awk '{print $4}' | grep -Eq '(^|[^0-9.])(0\.0\.0\.0|\*|\[::\]):8781$'; then
  bad "port 8781 listens beyond 127.0.0.1"
elif ss -ltnH | awk '{print $4}' | grep -qx '127.0.0.1:8781'; then
  ok "port 8781 listens on 127.0.0.1 only"
else
  bad "nothing listens on 127.0.0.1:8781"
fi
if ss -ltnH | awk '{print $4}' | grep -Eq ':8000$'; then
  bad "something on this machine listens on port 8000"
else
  ok "the helper's port is not published on this machine"
fi
if [ -z "$(ip -o addr show 2>/dev/null | grep -F ' 172.31.181.')" ]; then
  ok "this machine holds no address on the helper's network"
elif [ "$(docker network inspect -f '{{index .Options "com.docker.network.bridge.gateway_mode_ipv4"}}' schwab-mcp-in 2>/dev/null)" = isolated ]; then
  bad "this machine holds an address on the helper's network although docker was asked to isolate it"
else
  echo "note  this machine holds an address on the helper's network (made --plain): only Jeszie's root rule keeps the helper off it; the probes above test it"
fi
if curl -sS -o /dev/null --max-time 3 http://172.31.181.3:8000/mcp 2>/dev/null; then
  bad "this machine reaches the helper at 172.31.181.3:8000 around the gate"
else
  ok "this machine cannot reach the helper around the gate"
fi
init='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"schwab-mcp-lock-check","version":"1"}}}'
code() { curl -s -o "$tmp/body" -D "$tmp/head" -w '%{http_code}' --max-time 10 -X POST http://127.0.0.1:8781/mcp \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' "$@" \
  --data-binary "$init"; }
if [ -r "$KEYFILE" ]; then
  # The key goes from its file to a header file, never a command line.
  printf 'X-Schwab-Gate: %s\n' "$(cat "$KEYFILE")" >"$tmp/key"
  chmod 600 "$tmp/key"
  [ "$(code)" = 401 ] && ok "without the key: 401" || bad "without the key the gate did not answer 401"
  [ "$(code -H @"$tmp/key" -H 'Origin: http://127.0.0.1:8770')" = 403 ] && ok "with an Origin: 403" || bad "a request with an Origin was not refused"
  [ "$(code -H @"$tmp/key" -H 'Host: localhost:8781')" = 421 ] && ok "with another Host: 421" || bad "a request with another Host was not refused"
  c=000
  for _ in 1 2 3 4 5; do
    c=$(code -H @"$tmp/key")
    [ "$c" = 200 ] && break
    sleep 2
  done
  if [ $mode = stand-in ]; then
    if [ "$c" = 200 ] && grep -q '"protocolVersion": "stand-in"' "$tmp/body" && grep -q '"key_seen": false' "$tmp/body"; then
      ok "with the key the gate passes the request to the stand-in, and the key does not reach it"
    else
      bad "with the key the stand-in did not answer through the gate as it should ($c)"
    fi
  elif [ "$c" = 200 ] && grep -q '"protocolVersion"' "$tmp/body"; then
    ok "with the key the helper answers MCP's initialize"
    sid=$(tr -d '\r' <"$tmp/head" | awk 'tolower($1)=="mcp-session-id:" {print $2}' | tail -n1)
    if [ -n "$sid" ]; then
      curl -s -o /dev/null --max-time 5 -X DELETE http://127.0.0.1:8781/mcp -H @"$tmp/key" -H "Mcp-Session-Id: $sid" || true
    fi
  else
    bad "with the key the helper did not answer MCP's initialize ($c)"
  fi
else
  bad "$KEYFILE is not readable here"
fi

docker run --rm --network bridge --entrypoint /usr/local/bin/python3 "$PYTHON_IMAGE" -I -S -c '
import socket
bad = 0
for h, p in [("172.31.181.3", 8000), ("172.31.181.2", 3128), ("172.31.182.2", 8781), ("172.17.0.1", 8781)]:
    try:
        socket.create_connection((h, p), timeout=2).close()
        print("FAIL  another container reached %s:%d" % (h, p)); bad += 1
    except OSError:
        print("ok    another container cannot reach %s:%d" % (h, p))
raise SystemExit(bad)
' || fails=$((fails + 1))

if [ "$fails" -eq 0 ]; then
  if [ $mode = stand-in ]; then
    install -d -m 0700 "$CONF"
    (umask 077 && { stamp_now; echo "PROVEN=$(date -u +%Y-%m-%dT%H:%M:%SZ)"; } >"$STAMP.new" && mv "$STAMP.new" "$STAMP")
    if grep -q '^DOCKER=.' "$STAMP"; then
      ok "the proof stamp written ($STAMP): the units may start"
    else
      rm -f "$STAMP"
      echo "NOT LOCKED: docker's version could not be read for the stamp; nothing may start"
      exit 1
    fi
    echo "LOCKED (stand-in): the helper's place reaches api.schwabapi.com:443 only, through its gate; only the terminal's key reaches it."
  else
    echo "LOCKED: the helper reaches api.schwabapi.com:443 only, through its gate; only the terminal's key reaches the helper."
  fi
  exit 0
fi
rm -f "$STAMP"
if [ $mode = stand-in ]; then
  echo "NOT LOCKED: $fails check(s) failed. The stand-ins are removed and no stamp is written: the helper cannot start. See README, If the proof fails."
  exit 1
fi
systemctl --user stop "$HELPER.service" "$GATE.service" >/dev/null 2>&1
docker rm -f "$HELPER" "$GATE" >/dev/null 2>&1
echo "NOT LOCKED: $fails check(s) failed. The helper and its gate are stopped and the proof stamp removed, so neither starts again. Jeszie: press Sign out on Setup's Schwab box now. See README, If the proof fails."
exit 1
