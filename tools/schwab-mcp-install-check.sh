#!/usr/bin/env bash
set -uo pipefail
cd "$(dirname "$0")/.."

ROOT=${STATION_ROOT:-/opt/jz-terminal}
CONF=$HOME/.config/trading-schwab-mcp
IMAGES=$CONF/images.env
UNITS_DIR=$HOME/.config/systemd/user
UNITS=(trading-schwab-gate.service trading-schwab-mcp.service trading-schwab-mcp-restart.path trading-schwab-mcp-restart.service)
PIN=95ab0d45907a12b93ba0008a2072ec282a0644c2
PYTHON_TAG=python:3.14-slim
UV_TAG=ghcr.io/astral-sh/uv:python3.12-trixie-slim
IN_NET=schwab-mcp-in
OUT_NET=schwab-mcp-out
IN_SUBNET=172.31.181.0/28
OUT_SUBNET=172.31.182.0/28
EXPECTED_TOOLS="create_option_symbol get_account get_accounts get_advanced_option_chain get_advanced_price_history get_datetime get_instruments get_market_hours get_movers get_option_chain get_option_expiration_chain get_order get_orders get_quotes get_transaction get_transactions preview_bracket_order preview_equity_order preview_equity_trailing_stop_order preview_oco_order preview_option_combo_order preview_option_order preview_replacement_order preview_trigger_order"

fails=0
ok() { echo "ok    $*"; }
bad() { echo "FAIL  $*"; fails=$((fails + 1)); }
done_() {
  if [ "$fails" -eq 0 ]; then echo "ALL OK ($1)"; exit 0; fi
  echo "$fails check(s) failed ($1): stop here and report"
  exit 1
}

pre() {
  local free
  free=$(df -Pk "$ROOT" | awk 'NR==2 {print int($4/1024/1024)}')
  if [ "${free:-0}" -ge 4 ]; then ok "free disk: ${free} GB (4 GB needed for the build)"; else bad "free disk: ${free} GB; 4 GB needed (the bots' orders stop under 256 MB)"; fi
  local v
  v=$(timeout 15 docker version --format '{{.Server.Version}}' 2>/dev/null)
  if [ -z "$v" ]; then
    bad "docker does not answer for this user"
  elif [[ "${v%%.*}" =~ ^[0-9]+$ ]] && [ "${v%%.*}" -ge 28 ]; then
    ok "docker $v (28 or newer: an internal network can be isolated from this machine)"
  else
    bad "docker $v is older than 28: it cannot keep this machine's address off the helper's network"
  fi
  if [ "$(timedatectl show -p NTPSynchronized --value 2>/dev/null)" = yes ]; then
    ok "the clock is synchronised ($(date -u '+%Y-%m-%d %H:%M:%S') UTC)"
  else
    bad "the clock is not synchronised (timedatectl): the sign-in's days and Schwab's tokens go by it"
  fi
  for s in $IN_SUBNET $OUT_SUBNET; do
    local used
    used=$(docker network ls -q | xargs -r docker network inspect -f '{{.Name}} {{range .IPAM.Config}}{{.Subnet}} {{end}}' 2>/dev/null | grep -F " $s " | awk '{print $1}')
    if [ -n "$used" ] && [ "$used" != "$IN_NET" ] && [ "$used" != "$OUT_NET" ]; then
      bad "subnet $s is used by docker network $used"
    elif ip -4 route | grep -v "br-schwab" | grep -q "^${s%/*}"; then
      bad "subnet $s is routed on this machine already"
    else
      ok "subnet $s is free for the helper"
    fi
  done
  if ss -ltnH | awk '{print $4}' | grep -Eq ':8781$' && ! docker inspect trading-schwab-gate >/dev/null 2>&1; then
    bad "something else listens on port 8781"
  else
    ok "port 8781 is free (or the gate's)"
  fi
  done_ pre
}

networks() {
  local plain=no mode=(-o com.docker.network.bridge.gateway_mode_ipv4=isolated)
  for a in "$@"; do [ "$a" = --plain ] && plain=yes; done
  [ $plain = yes ] && mode=()
  if ! docker network inspect "$IN_NET" >/dev/null 2>&1; then
    if docker network create --driver bridge --internal \
      --subnet "$IN_SUBNET" --gateway 172.31.181.1 \
      -o com.docker.network.bridge.name=br-schwab-in \
      "${mode[@]}" \
      "$IN_NET" >/dev/null; then
      ok "made $IN_NET (internal; this machine holds no address on it)"
    else
      bad "docker refused $IN_NET as an isolated internal network: see README, If the proof fails"
      done_ networks
    fi
  fi
  if ! docker network inspect "$OUT_NET" >/dev/null 2>&1; then
    docker network create --driver bridge --subnet "$OUT_SUBNET" --gateway 172.31.182.1 \
      -o com.docker.network.bridge.name=br-schwab-out "$OUT_NET" >/dev/null \
      && ok "made $OUT_NET" || bad "docker refused $OUT_NET"
  fi
  [ "$(docker network inspect -f '{{.Internal}}' "$IN_NET")" = true ] && ok "$IN_NET is internal" || bad "$IN_NET is not internal"
  if [ $plain = yes ]; then
    echo "note  $IN_NET is not isolated: Jeszie's root rule (README, If the proof fails) must be on; the lock check proves it"
  else
    [ "$(docker network inspect -f '{{index .Options "com.docker.network.bridge.gateway_mode_ipv4"}}' "$IN_NET")" = isolated ] \
      && ok "docker was asked to isolate $IN_NET" || bad "$IN_NET was not made isolated"
    if ! ip link show br-schwab-in >/dev/null 2>&1; then
      echo "note  br-schwab-in is not up yet; the stand-in proof checks this machine's addresses on it"
    elif [ -n "$(ip -o addr show dev br-schwab-in | awk '$3 == "inet" || ($3 == "inet6" && $4 !~ /^fe80/)')" ]; then
      bad "this machine holds an address on br-schwab-in: docker did not isolate it (README, If the proof fails)"
    else
      ok "this machine holds no address on br-schwab-in"
    fi
  fi
  [ "$(docker network inspect -f '{{index .Options "com.docker.network.bridge.name"}}' "$IN_NET")" = br-schwab-in ] \
    && ok "$IN_NET's bridge is br-schwab-in" || bad "$IN_NET's bridge is not named br-schwab-in"
  [ "$(docker network inspect -f '{{range .IPAM.Config}}{{.Subnet}}{{end}}' "$IN_NET")" = "$IN_SUBNET" ] && ok "$IN_NET is $IN_SUBNET" || bad "$IN_NET is not $IN_SUBNET"
  [ "$(docker network inspect -f '{{.Internal}}' "$OUT_NET")" = false ] && ok "$OUT_NET reaches out (the gate's way to Schwab)" || bad "$OUT_NET is internal"
  [ "$(docker network inspect -f '{{.EnableIPv6}}' "$IN_NET")" = false ] && [ "$(docker network inspect -f '{{.EnableIPv6}}' "$OUT_NET")" = false ] \
    && ok "no IPv6 on either" || bad "IPv6 is on"
  done_ networks
}

digest_of() {
  docker image inspect -f '{{range .RepoDigests}}{{println .}}{{end}}' "$1" 2>/dev/null | grep -m1 '@sha256:'
}

build() {
  docker pull -q "$PYTHON_TAG" >/dev/null && docker pull -q "$UV_TAG" >/dev/null || { bad "the base images could not be pulled"; done_ build; }
  local py uv id rev
  py=$(digest_of "$PYTHON_TAG")
  uv=$(digest_of "$UV_TAG")
  [ -n "$py" ] && [ -n "$uv" ] || { bad "no digest for the base images"; done_ build; }
  ok "python image: $py"
  ok "uv image: $uv"
  docker build -q -t "schwab-mcp:${PIN:0:12}" \
    --build-arg "PYTHON_IMAGE=$py" --build-arg "UV_IMAGE=$uv" --build-arg "SCHWAB_MCP_COMMIT=$PIN" \
    -f sidecar/schwab-mcp/Containerfile sidecar/schwab-mcp >/dev/null || { bad "the helper's image did not build"; done_ build; }
  id=$(docker image inspect -f '{{.Id}}' "schwab-mcp:${PIN:0:12}")
  rev=$(docker image inspect -f '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$id")
  [ "$rev" = "$PIN" ] && ok "the image is from the pin ($rev)" || bad "the image's revision is $rev, not the pin"
  local said
  said=$(docker run --rm --network none --entrypoint /opt/venv/bin/python "$id" -c '
import logging, sys
logging.basicConfig()
print("probe-out account 12345678 Bearer I0.b2F1dGgyYmFjazEyMzQ1Njc4OTA=")
sys.stderr.write("probe-err 87654321\n")
logging.getLogger("probe").warning("probe-log A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4")
' 2>&1)
  if [ "$(printf '%s\n' "$said" | grep -c 'probe-')" -ge 3 ] \
    && ! printf '%s' "$said" | grep -qE '12345678|87654321|b2F1dGgy|A1B2C3D4E5F6' \
    && [ "$(printf '%s\n' "$said" | grep -c '\[hidden\]')" -ge 3 ]; then
    ok "the image's python hides a made-up number, token and hash on stdout, stderr and its log (the helper's own server lines are checked in the journal at running)"
  else
    bad "the image's python printed a made-up number, token or hash whole, or printed nothing"
  fi
  [ "$(docker image inspect -f '{{.Config.User}}' "$id")" = 10001:10001 ] && ok "the image's own user is not root" || bad "the image's user is root"
  local with
  with=$(docker run --rm --network none --entrypoint /opt/venv/bin/python "$id" -I -c 'print(open("/opt/venv/BUILT-WITH").read().strip()[:200])' 2>/dev/null | tr -cd 'A-Za-z0-9.:=+~_ -')
  [ -n "$with" ] && ok "built with: $with" || bad "the image does not say what it was built with"
  install -d -m 0700 "$CONF"
  umask 077
  printf 'PYTHON_IMAGE=%s\nUV_IMAGE=%s\nHELPER_IMAGE=%s\nHELPER_REVISION=%s\nBUILT_WITH=%s\nBUILT=%s\n' \
    "$py" "$uv" "$id" "$rev" "$with" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$IMAGES"
  ok "wrote $IMAGES (copy its lines into docs/notes.md, Schwab helper images)"
  cat "$IMAGES"
  done_ build
}

units() {
  if [ ! -r "$CONF/proven" ]; then
    bad "the lock was not proven with the stand-in yet: tools/schwab-mcp-lock-check.sh --stand-in first"
    done_ units
  fi
  install -d "$UNITS_DIR"
  for u in "${UNITS[@]}"; do install -m 0644 "sidecar/schwab-mcp/$u" "$UNITS_DIR/$u"; done
  systemctl --user daemon-reload
  local why
  if why=$(tools/schwab-mcp-lock-check.sh --stamp); then
    ok "the stand-in proof's stamp matches this docker, these images, gate.py and units"
  else
    bad "$why"
  fi
  systemctl --user enable --now trading-schwab-mcp-restart.path >/dev/null 2>&1 && ok "the restart path unit is on" || bad "the restart path unit did not start"
  systemctl --user enable trading-schwab-gate.service trading-schwab-mcp.service >/dev/null 2>&1 && ok "gate and helper enabled (they start at the next sign-in)" || bad "the units could not be enabled"
  same_units
  done_ units
}

same_units() {
  for u in "${UNITS[@]}"; do
    if cmp -s "sidecar/schwab-mcp/$u" "$UNITS_DIR/$u"; then ok "$u matches git"; else bad "$u differs from sidecar/schwab-mcp/$u"; fi
    local frag drop
    frag=$(systemctl --user show -p FragmentPath --value "$u" 2>/dev/null)
    drop=$(systemctl --user show -p DropInPaths --value "$u" 2>/dev/null)
    want "$u is read from $UNITS_DIR" "$frag" "$UNITS_DIR/$u"
    want "$u has no drop-in" "$drop" ""
  done
}

want() {
  if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got [$2], want [$3]"; fi
}

running() {
  same_units
  [ -r "$IMAGES" ] || { bad "$IMAGES is missing (build first)"; done_ running; }
  # shellcheck disable=SC1090
  . "$IMAGES"
  local uid gid
  uid=$(id -u); gid=$(id -g)
  for c in trading-schwab-gate trading-schwab-mcp; do
    [ "$(docker inspect -f '{{.State.Running}}' "$c" 2>/dev/null)" = true ] || { bad "$c is not running"; done_ running; }
    want "$c: read-only root" "$(docker inspect -f '{{.HostConfig.ReadonlyRootfs}}' "$c")" true
    want "$c: every capability dropped" "$(docker inspect -f '{{join .HostConfig.CapDrop ","}}' "$c")" ALL
    want "$c: no added capability" "$(docker inspect -f '{{join .HostConfig.CapAdd ","}}' "$c")" ""
    want "$c: no new privileges" "$(docker inspect -f '{{join .HostConfig.SecurityOpt ","}}' "$c")" no-new-privileges
    want "$c: runs as $uid:$gid" "$(docker inspect -f '{{.Config.User}}' "$c")" "$uid:$gid"
    want "$c: not privileged" "$(docker inspect -f '{{.HostConfig.Privileged}}' "$c")" false
    want "$c: log capped" "$(docker inspect -f '{{index .HostConfig.LogConfig.Config "max-size"}}' "$c")" "$([ $c = trading-schwab-gate ] && echo 1m || echo 5m)"
    local env
    env=$(docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$c" | cut -d= -f1 | grep -E '^(SCHWAB|MCP_|DISCORD|SIGNAL|FASTMCP)' || true)
    want "$c: no SCHWAB_, MCP_, DISCORD, SIGNAL variable" "$env" ""
  done
  local h=trading-schwab-mcp g=trading-schwab-gate
  want "helper: the pinned image" "$(docker inspect -f '{{.Image}}' $h)" "$HELPER_IMAGE"
  want "gate: the python image by digest" "$(docker inspect -f '{{.Image}}' $g)" "$(docker image inspect -f '{{.Id}}' "$PYTHON_IMAGE")"
  want "helper: on $IN_NET only" "$(docker inspect -f '{{range $k, $v := .NetworkSettings.Networks}}{{$k}} {{end}}' $h)" "$IN_NET "
  want "gate: on its two networks only" "$(docker inspect -f '{{range $k, $v := .NetworkSettings.Networks}}{{$k}} {{end}}' $g | tr ' ' '\n' | sort | xargs)" "$IN_NET $OUT_NET"
  want "helper: no published port" "$(docker inspect -f '{{range $p, $b := .HostConfig.PortBindings}}{{$p}} {{end}}' $h)" ""
  want "gate: 8781 on 127.0.0.1 only" "$(docker inspect -f '{{range $p, $b := .HostConfig.PortBindings}}{{$p}}={{range $b}}{{.HostIp}}:{{.HostPort}}{{end}} {{end}}' $g)" "8781/tcp=127.0.0.1:8781 "
  want "helper: its variables" "$(docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' $h | grep -E '^(XDG_DATA_HOME|HOME|HTTPS_PROXY|HTTP_PROXY|ALL_PROXY|NO_PROXY)=' | sort | xargs)" "HOME=/tmp HTTPS_PROXY=http://172.31.181.2:3128 XDG_DATA_HOME=/data"
  want "helper: its two mounts" "$(docker inspect -f '{{range .Mounts}}{{.Source}}>{{.Destination}}:{{.RW}} {{end}}' $h | tr ' ' '\n' | LC_ALL=C sort | xargs)" \
    "$ROOT/schwab/mcp/token.json>/data/schwab-mcp/token.json:true $ROOT/schwab/mcp>/data/schwab-mcp:false"
  want "gate: its two mounts, read only" "$(docker inspect -f '{{range .Mounts}}{{.Source}}>{{.Destination}}:{{.RW}} {{end}}' $g | tr ' ' '\n' | sort | xargs)" \
    "$ROOT/schwab/gate>/gate/key:false $ROOT/sidecar/schwab-mcp/gate.py>/gate/gate.py:false"
  want "helper: each file at most 1 MB" "$(docker inspect -f '{{range .HostConfig.Ulimits}}{{.Name}}={{.Hard}} {{end}}' $h)" "fsize=1048576 "
  want "helper: started read only (no danger flag, no approval backend)" \
    "$(docker inspect -f '{{join .Args " "}}' $h | grep -cE 'jesus|discord|signal')" 0
  for n in $IN_NET $OUT_NET; do
    local who
    who=$(docker network inspect -f '{{range .Containers}}{{.Name}} {{end}}' "$n" | tr ' ' '\n' | grep -v '^$' | sort | xargs)
    if [ "$n" = "$IN_NET" ]; then want "$n holds the helper and the gate only" "$who" "trading-schwab-gate trading-schwab-mcp"; else want "$n holds the gate only" "$who" "trading-schwab-gate"; fi
  done
  journal
  local tools
  tools=$(tools/schwab-mcp-check.sh 2>&1 | xargs)
  want "the helper's tools are the 24 read-only ones" "$tools" "$EXPECTED_TOOLS"
  if printf '%s\n' "$tools" | tr ' ' '\n' | grep -Eiq '^(place|replace|cancel)_'; then bad "the helper offers a tool that places, replaces or cancels"; else ok "no tool that places, replaces or cancels"; fi
  tools/schwab-mcp-lock-check.sh || fails=$((fails + 1))
  done_ running
}

journal() {
  local j n rc
  j=$(journalctl --user -u trading-schwab-mcp -u trading-schwab-gate --since "-2 days" -o cat 2>/dev/null)
  rc=$?
  n=$(printf '%s\n' "$j" | grep -c . || true)
  if [ $rc -ne 0 ] || [ "$n" -eq 0 ]; then
    bad "the journal of the two units could not be read or holds no line (journalctl exit $rc): nothing was searched"
  else
    ok "the journal read: $n lines of the two units"
    for p in 'Bearer ' 'access_token' 'refresh_token' 'client_secret' 'client_id' '[0-9A-Fa-f]{40,}' '[0-9]{8,}'; do
      n=$(printf '%s' "$j" | grep -cE -- "$p" || true)
      want "journal lines with $p" "$n" 0
    done
  fi
  j=$(docker logs trading-schwab-mcp 2>&1)
  rc=$?
  n=$(printf '%s\n' "$j" | grep -c . || true)
  if [ $rc -ne 0 ] || [ "$n" -eq 0 ]; then
    bad "docker's log of the helper could not be read or holds no line (exit $rc): nothing was searched"
  else
    n=$(printf '%s' "$j" | grep -cE -- '[0-9A-Fa-f]{40,}|[0-9]{8,}|Bearer |refresh_token' || true)
    want "docker's own log of the helper: no hash, number or token" "$n" 0
  fi
}

signout() {
  local wait=no rounds=1
  for a in "$@"; do [ "$a" = --wait ] && wait=yes; done
  [ $wait = yes ] && rounds=35
  for i in $(seq 1 $rounds); do
    local r t
    r=$(docker inspect -f '{{.State.Running}}' trading-schwab-mcp 2>/dev/null || echo gone)
    t=$([ -e "$ROOT/schwab/mcp/token.json" ] && echo there || echo gone)
    if [ "$r" = true ] || [ "$t" = there ]; then
      bad "minute $i: the helper is ${r/true/running}, its token file is $t"
      done_ signout
    fi
    ok "minute $i: the helper is stopped and its token file is gone"
    [ "$i" -lt "$rounds" ] && sleep 60
  done
  done_ signout
}

remove() {
  local yes=no
  for a in "$@"; do [ "$a" = --yes ] && yes=yes; done
  if [ $yes = no ]; then
    echo "remove takes away the units, both containers, the helper's image, both networks, $IMAGES, the proof stamp and $ROOT/schwab/mcp/ and $ROOT/schwab/gate/; the terminal keeps schwab/app.key and its own sign-in. Run again with --yes."
    exit 1
  fi
  systemctl --user disable --now trading-schwab-mcp-restart.path trading-schwab-mcp.service trading-schwab-gate.service >/dev/null 2>&1
  for c in trading-schwab-mcp trading-schwab-gate; do docker rm -f "$c" >/dev/null 2>&1; done
  if [ -r "$IMAGES" ]; then
    local id
    id=$(sed -n 's/^HELPER_IMAGE=//p' "$IMAGES")
    [ -n "$id" ] && docker image rm "$id" >/dev/null 2>&1
  fi
  docker image rm "schwab-mcp:${PIN:0:12}" >/dev/null 2>&1
  for n in $IN_NET $OUT_NET; do docker network rm "$n" >/dev/null 2>&1; done
  for u in "${UNITS[@]}"; do rm -f "$UNITS_DIR/$u"; done
  systemctl --user daemon-reload
  rm -f "$IMAGES" "$CONF/proven"
  rm -rf "$ROOT/schwab/mcp" "$ROOT/schwab/gate"
  for c in trading-schwab-mcp trading-schwab-gate; do docker inspect "$c" >/dev/null 2>&1 && bad "$c is still there" || ok "$c gone"; done
  for n in $IN_NET $OUT_NET; do docker network inspect "$n" >/dev/null 2>&1 && bad "$n is still there" || ok "$n gone"; done
  [ -e "$ROOT/schwab/mcp" ] && bad "schwab/mcp is still there" || ok "schwab/mcp gone"
  done_ remove
}

case "${1:-}" in
  pre) pre ;;
  networks) shift; networks "$@" ;;
  build) build ;;
  units) units ;;
  running) running ;;
  journal) journal; done_ journal ;;
  signout) shift; signout "$@" ;;
  remove) shift; remove "$@" ;;
  *) awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"; exit 2 ;;
esac
