#!/usr/bin/env bash
# serving_check.sh <pid> <port>: whether that program has the port and answers on it. A left-over
# copy of the program would answer too.
set -uo pipefail
pid="${1:?a process id}"
port="${2:?a port}"
ss -Hltnp "sport = :$port" 2>/dev/null | grep -q "pid=$pid," || exit 1
curl -s -o /dev/null --max-time 5 "http://127.0.0.1:$port/api/session"
