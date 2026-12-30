# The Schwab helper (schwab-mcp), read only, locked to Schwab

ASKJ, the terminal's chat, reads Schwab market data and Jeszie's Schwab
account through jkoelker/schwab-mcp, run here as a helper on this machine.
Pinned to commit `95ab0d45907a12b93ba0008a2072ec282a0644c2` (MIT). It is
started read only: no Discord or Signal approval backend, no
`--jesus-take-the-wheel`, so it registers no tool that places, replaces or
cancels an order. The terminal also refuses every tool not on its own fixed
list, and stops the helper if it ever offers a write tool
(docs/terminal.md, Schwab in ASKJ).

## What is here

- `Containerfile`: builds the helper from the pinned commit only (it checks
  the commit it fetched), from the commit's own `uv.lock` with no
  development tools and no technical-analysis extra, on base images named
  by digest, into a slim image with no git, no uv and no compiler, user
  10001. Not pinned, and recorded instead (`BUILT_WITH`): hatchling, which
  makes the helper's own wheel, and git and ca-certificates in the build
  stage (the Containerfile says why). `sitecustomize.py` goes in with it:
  everything the helper writes to its output is masked first (a token, an
  account hash or number becomes `[hidden]`) and httpx logs no request
  address.
- `gate.py`: the helper's gate, standard library only, run by the same
  python image (by digest) with this file mounted read only. Its one way
  in: the terminal's requests on `127.0.0.1:8781`, passed on only with the
  terminal's key (`schwab/gate/key`), Host `127.0.0.1:8781` and no Origin.
  Its one way out: a tunnel to `api.schwabapi.com:443` and nowhere else
  (the name resolved by the gate, only a public address used, the TLS
  server name checked). Each side has its own 16 connections; its log is
  fixed words only, at most 20 refusals a minute. `test_gate.py` tests it
  on this machine's loopback.
- `trading-schwab-gate.service` and `trading-schwab-mcp.service` (systemd,
  user): the gate on two networks of its own, and the helper on one,
  `schwab-mcp-in`, which docker makes internal (no route out) with no
  address of this machine on it. The helper: read-only root, a 16 MB /tmp,
  every capability dropped, no new privileges, 384 MB, 128 processes, one
  CPU, no published port; its folder `schwab/mcp/` read only except
  `token.json`, each file at most 1 MB, docker's log of it at most 5 MB.
  Both run their image by ID or digest from
  `~/.config/trading-schwab-mcp/images.env` (written by the build step).
  Neither starts until the lock was proven on this machine with the
  stand-in: each runs `tools/schwab-mcp-lock-check.sh --stamp` first, which
  passes only when the proof's stamp matches this docker, these images,
  this gate.py and these units. Restarted on failure after 15 s, backing
  off to 5 minutes, given up after 4 failed starts in 15 minutes. Neither
  starts until the terminal has written the key and the helper's two
  files.
- `trading-schwab-mcp-restart.path` and `.service`: the helper reads its
  token file only when it starts, so the terminal writes
  `schwab/mcp/restart` when Jeszie signs in, signs out, saves a new Client
  ID and Secret, or renews the token itself; this restarts the helper
  (signed out: it stops, and stays stopped).
- `../../tools/schwab-mcp-install-check.sh`: each install step below, with
  its checks. `../../tools/schwab-mcp-lock-check.sh`: the proof, from the
  helper's own side, that it reaches Schwab's API and nothing else (with
  `--stand-in` before any sign-in). `../../tools/schwab-mcp-check.sh`: the
  helper's tool names.

## How the secrets reach it

Only through files the terminal writes (folders 0700, files 0600, each
through a temporary file and a rename):

- `schwab/mcp/credentials.yaml`: `client_id` and `client_secret`, written
  when Jeszie saves them on Setup (or with `station schwab-keys`). The
  helper finds it as `$XDG_DATA_HOME/schwab-mcp/credentials.yaml`, so the
  unit sets `XDG_DATA_HOME=/data` (not a secret).
- `schwab/mcp/token.json`: the sign-in, in schwab-py's own format, written
  when Jeszie signs in on Setup and when the terminal renews. Sign out
  removes it; the helper cannot write it back (its folder is read only,
  and the file it holds open is the removed one).
- `schwab/gate/key`: the gate's key, made once. Only the gate mounts that
  folder. Any program running as Jeszie can read it, as it can read every
  file here; no other user can.

Never an `--env` with a secret and never an `Environment=` line:
`docker inspect` and `systemctl show` print those. The containers run as
Jeszie's own user (`--user %U:%G`), so they can read the 0600 files.

## Who renews the token

The access token lives 30 minutes. The helper renews it only before a
request of its own (schwab-py: within 5 minutes of its end), so while
nobody asks ASKJ anything it would never renew. The terminal keeps it
fresh while a sign-in exists, whether or not anything reads:

- Once a minute, and before any of the terminal's own Schwab reads, it
  looks at how long the access token has left. With 5 minutes or more,
  nothing is done.
- Inside the last 5 minutes, if the helper answered in the last 3
  minutes, the terminal nudges it (one market-hours call through the
  gate) and reads `token.json` back for 5 seconds. A newer token there is
  the helper's renewal, and the terminal takes it.
- If none came in those 5 seconds, or the helper is not running, the
  terminal renews with the refresh token, writes `tokens.key` and
  `token.json`, and writes `restart`, so the helper restarts and reads it.
- With nothing reading, that is one renewal about every 25 minutes.
- One renewal at a time (the job lock in the service, `schwab/.lock`
  across processes, and nothing sent when another renewal came first).
  At most one try a minute; a failure is tried again 5 minutes on (at once
  by Setup's Test), shown on Setup and said once on Telegram.
- `station schwab-probe` and Setup's Test use the same path, so both work
  at any hour.

One weekly sign-in, on Setup, feeds both. The helper will not start on a
sign-in older than 5 days (its own rule): Setup says when that day comes.

## Install (the guide)

Nothing here was built or run by the build session. First install the
terminal's build as usual (merge, then `tools/install.sh`). Then, in
`/opt/jz-terminal`, one step at a time, in order. Each step
says what good looks like. At the first step that does not end as it
says, stop, do what that step says, and report.

1. **Before anything.**
   `tools/schwab-mcp-install-check.sh pre`
   Good: the last line is `ALL OK (pre)`.
   If not: read the FAIL line. Free disk: free 4 GB, run again. Docker
   older than 28, a clock not synchronised, a subnet or port 8781 in use: stop and report;
   do not go on.

2. **The two networks.**
   `tools/schwab-mcp-install-check.sh networks`
   Good: `ALL OK (networks)`. A `note  br-schwab-in is not up yet` line is
   fine (step 5 checks it).
   If not: "refused ... as an isolated internal network" or "this machine
   holds an address on br-schwab-in": see "If the proof fails" below.
   Anything else: report.

3. **The images.**
   `tools/schwab-mcp-install-check.sh build`
   Good: `ALL OK (build)`, then six lines (`PYTHON_IMAGE=` to `BUILT=`).
   Copy those six lines into docs/notes.md under "Schwab helper images",
   replacing the empty ones, and commit:
   `git commit -m "Schwab helper images, as built" docs/notes.md`
   If not: report the FAIL line. Nothing runs yet; nothing to undo.

4. **The gate's own tests.**
   `timeout 120 python3 -I -S sidecar/schwab-mcp/test_gate.py`
   Good: `Ran 13 tests` and then `OK`.
   If not: report the failing test's name. Do not go on.

5. **The gate started and the lock proven with the stand-in.** No
   sign-in is used: the gate runs with a throwaway key, and in the
   helper's place runs a stand-in from the same image, with the same
   flags, holding an empty folder (no credentials, no token).
   `tools/schwab-mcp-lock-check.sh --stand-in`
   Good: the last two lines are `ok    the proof stamp written (...)` and
   `LOCKED (stand-in): ...`. Both stand-ins are gone afterwards.
   If not: the last line is `NOT LOCKED`; nothing can start (no stamp).
   If a FAIL line says the helper reached one of this machine's addresses
   or this machine holds an address on the helper's network: "If the proof
   fails" below. If it says an outside name was looked up: stop and
   report (no fix without changing docker). Any other FAIL: report.

6. **The units.** Only after step 5 ended LOCKED.
   `tools/schwab-mcp-install-check.sh units`
   Good: `ALL OK (units)`.
   If not: "not proven with the stand-in yet" or "proven for another
   docker, image, gate.py or unit": step 5 again, then this step. "has a
   drop-in" or "is read from" another place: remove the file or folder it
   names, then this step again. Anything else: report.

7. **The sign-in feeds the helper.** Jeszie signs in on Setup's Schwab box
   (Sign in to Schwab, in Safari or Chrome).
   Good: within two minutes Setup's Helper line says
   `Helper: running · ... 24 tools offered, 12 allowed`.
   If it still says not running: run
   `systemctl --user status trading-schwab-gate trading-schwab-mcp --no-pager`
   and report what it says (a refused stamp names its reason: step 5, 6
   and this step again). If it says "stopped by the terminal", it names
   why: report it.

8. **The running checks, the lock again on the real helper.**
   `tools/schwab-mcp-install-check.sh running`
   Good: a `LOCKED: ...` line and then `ALL OK (running)`.
   If `NOT LOCKED`: the script has already stopped the helper and the gate
   and removed the stamp, so neither starts again. Jeszie presses Sign out
   on Setup's Schwab box now. Report every FAIL line; "If the proof fails"
   below.
   If another FAIL: `systemctl --user stop trading-schwab-mcp trading-schwab-gate`,
   Jeszie presses Sign out, report.

9. **Sign out stops it.** Jeszie presses Sign out on Setup's Schwab box,
   then:
   `tools/schwab-mcp-install-check.sh signout --wait`
   Good: 35 lines `ok    minute N: the helper is stopped ...` and
   `ALL OK (signout)` (35 minutes).
   If not: `systemctl --user stop trading-schwab-mcp trading-schwab-gate`
   and report. When good, Jeszie signs in again and the Helper line says
   running (as step 7).

10. **ASKJ.** Ask ASKJ one plain question, then "What is SPY's Schwab
    quote?" and "Show my Schwab positions."
    Good: the answers come; any account number shows as `…123`.
    If not: turn Schwab off for ASKJ with Setup's "ASKJ: on / off" (no
    restart needed) and report.

11. **The logs after real answers.**
    `tools/schwab-mcp-install-check.sh journal`
    Good: `ALL OK (journal)`.
    If not: `systemctl --user stop trading-schwab-mcp trading-schwab-gate`,
    Jeszie presses Sign out, report.

Later, after a docker upgrade, a new build of the images, or a commit that
changes gate.py or a unit: the helper does not start (and if running, the
terminal stops it), and Setup's Helper line says why. Then steps 3 (only
for new images), 5 and 6 again, and a sign-in (or
`systemctl --user start trading-schwab-mcp`).

To take it all away: `tools/schwab-mcp-install-check.sh remove --yes`.

## If the proof fails

The lock leans on two things docker does here: an internal network with
`gateway_mode_ipv4=isolated` gives this machine no address on it (so the
helper cannot reach this machine's own ports), and docker's resolver does
not look up outside names for a container on an internal network only.
`tools/schwab-mcp-lock-check.sh` tests both from inside the helper's place.

- If `networks` cannot make the isolated network, or the lock check says
  the helper reached one of this machine's addresses: if the real helper
  runs, `systemctl --user stop trading-schwab-mcp trading-schwab-gate`.
  The fix needs root, so it is Jeszie's to run: three commands, one rule
  for IPv4 and one for IPv6 that drop anything from the helper's bridge
  (its name is fixed, `br-schwab-in`) to this machine, kept across
  restarts by a small root unit:

      printf '[Unit]\nDescription=Keep the Schwab helper network off this machine\nBefore=docker.service\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/usr/sbin/iptables -I INPUT -i br-schwab-in -j DROP\nExecStart=/usr/sbin/ip6tables -I INPUT -i br-schwab-in -j DROP\n[Install]\nWantedBy=multi-user.target\n' | sudo tee /etc/systemd/system/schwab-helper-lock.service >/dev/null
      sudo systemctl daemon-reload
      sudo systemctl enable --now schwab-helper-lock.service

  Then `docker network rm schwab-mcp-in` if it is there,
  `tools/schwab-mcp-install-check.sh networks --plain` (a `note` line says
  the network is not isolated: expected), and step 5 again
  (`tools/schwab-mcp-lock-check.sh --stand-in`): it must say `LOCKED`.
  Then go on from step 6.
- If it says the helper looked up an outside name: report; that is a
  docker version that forwards an internal network's names, and there is
  no fix without changing docker.

An address list for api.schwabapi.com in a firewall is not a sound lock on
its own: its addresses move. The name is checked by the gate.

## What it logs

The helper's output goes to the user journal (the unit's output), masked
first: its start lines, the HTTP server's request lines (no secret), and
the text of a failed Schwab call with any hash, token or number hidden.
The gate logs fixed words per refusal, at most 20 a minute, never a key,
a body or a target the helper sent. The terminal's own logs hold only each
Schwab call's tool name, size and time.

The technical-analysis tools (`schwab-mcp[ta]`, pandas) can be added later
by building with the `ta` group and dropping `--no-technical-tools`, and
their names added to the terminal's list in its own build.
