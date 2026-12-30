#!/usr/bin/env bash
set -euo pipefail

URL=http://127.0.0.1:8781/mcp
ROOT=${STATION_ROOT:-/opt/jz-terminal}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
chmod 700 "$tmp"
# The gate's key goes from its file to a header file, never a command line.
[ -r "$ROOT/schwab/gate/key" ] || { echo "$ROOT/schwab/gate/key is not readable" >&2; exit 1; }
printf 'X-Schwab-Gate: %s\n' "$(cat "$ROOT/schwab/gate/key")" >"$tmp/key"
chmod 600 "$tmp/key"

post() {
  local body=$1 hdr=$2 out=$3
  shift 3
  curl -sS --max-time 15 -o "$out" -D "$hdr" -X POST "$URL" \
    -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -H @"$tmp/key" "$@" \
    --data-binary "$body"
}

init='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"schwab-mcp-check","version":"1"}}}'
post "$init" "$tmp/h1" "$tmp/b1" || { echo "the helper did not answer at $URL" >&2; exit 1; }
sid=$(tr -d '\r' <"$tmp/h1" | awk 'tolower($1)=="mcp-session-id:" {print $2}' | tail -n1)
ver=$(python3 -I - "$tmp/b1" <<'PY'
import json, sys
text = open(sys.argv[1], encoding="utf-8").read()
for line in [text] + [l[5:] for l in text.splitlines() if l.startswith("data:")]:
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if isinstance(m, dict) and m.get("id") == 1 and "result" in m:
        print(m["result"].get("protocolVersion", ""))
        break
PY
)
[ -n "$ver" ] || { echo "the helper's initialize answer could not be read" >&2; exit 1; }
hs=(-H "MCP-Protocol-Version: $ver")
[ -n "$sid" ] && hs+=(-H "Mcp-Session-Id: $sid")
post '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$tmp/h2" "$tmp/b2" "${hs[@]}" >/dev/null
post '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' "$tmp/h3" "$tmp/b3" "${hs[@]}"
python3 -I - "$tmp/b3" <<'PY'
import json, sys
text = open(sys.argv[1], encoding="utf-8").read()
for line in [text] + [l[5:] for l in text.splitlines() if l.startswith("data:")]:
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if isinstance(m, dict) and m.get("id") == 2 and "result" in m:
        for name in sorted(t.get("name", "?") for t in m["result"].get("tools", [])):
            print(name)
        sys.exit(0)
print("the helper's tool list could not be read", file=sys.stderr)
sys.exit(1)
PY
if [ -n "$sid" ]; then
  curl -sS --max-time 5 -o /dev/null -X DELETE "$URL" -H @"$tmp/key" -H "Mcp-Session-Id: $sid" "${hs[@]}" || true
fi
