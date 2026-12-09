#!/usr/bin/env bash
# Smoke check of a built Linux gateway (scripts/build-linux-gateways.sh) on
# this Linux host, without a network: the binary as the app's hub
# (app-hub), `machines add` of a "remote" played by a fake ssh that runs the
# commands here under another HOME with the fake backend, the remote
# online through remote-bridge, then removed with its files.
#
#   scripts/check-linux-gateway.sh OUT_DIR/yahui-gateway-linux-<this arch>
#
# Works in the fixed /tmp/yahui-check-linux-gateway, made fresh and removed by that literal path.
set -euo pipefail
gw="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
rm -rf /tmp/yahui-check-linux-gateway
mkdir /tmp/yahui-check-linux-gateway
w=/tmp/yahui-check-linux-gateway
cleanup() {
  "$gw" stop --state-dir "$w/remote/.yahui/state" >/dev/null 2>&1 || true
  [ -n "${hub_pid:-}" ] && kill "$hub_pid" 2>/dev/null || true
  rm -rf /tmp/yahui-check-linux-gateway
}
trap cleanup EXIT
mkdir -p "$w/bin" "$w/payloads" "$w/remote/.config/herdr" "$w/home"
arch="$(uname -m)"; [ "$arch" = arm64 ] && arch=aarch64
cp "$gw" "$w/payloads/yahui-gateway-linux-$arch"
cat > "$w/bin/ssh" <<'EOF'
#!/bin/sh
while [ $# -gt 0 ]; do case "$1" in -o) shift 2 ;; --) shift; break ;; -*) shift ;; *) break ;; esac; done
shift
cmd=$(printf '%s' "$*" | sed "s|--backend herdr|--backend fake --fake-world $FAKE_WORLD|")
HOME="$FAKE_REMOTE_HOME" exec /bin/sh -c "$cmd"
EOF
chmod 755 "$w/bin/ssh"
# A "Herdr" that answers on the remote's default socket.
python3 -c 'import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(); time.sleep(120)' \
  "$w/remote/.config/herdr/herdr.sock" &
herdr_pid=$!
export HOME="$w/home" YAHUI_SSH="$w/bin/ssh" YAHUI_PAYLOAD_DIR="$w/payloads" FAKE_REMOTE_HOME="$w/remote" FAKE_WORLD="$w/world.json"
"$gw" --version
mkfifo "$w/lifeline"
"$gw" app-hub --home "$w/app" < "$w/lifeline" > "$w/ready" 2> "$w/hub.log" &
hub_pid=$!
exec 3> "$w/lifeline"
for _ in $(seq 1 100); do [ -S "$w/app/run/hub.sock" ] && break; sleep 0.1; done
head -1 "$w/ready"
"$gw" machines --home "$w/app" add --target me@box | tee "$w/add.out"
grep -q '"event":"done"' "$w/add.out"
id="$(sed -n 's/.*"event":"done".*"id":"\([^"]*\)".*/\1/p' "$w/add.out" | head -1)"
for _ in $(seq 1 100); do
  "$gw" machines --home "$w/app" list | grep -q '"connection":"online"' && break; sleep 0.2
done
"$gw" machines --home "$w/app" list
"$gw" machines --home "$w/app" list | grep -q '"connection":"online"'
"$gw" machines --home "$w/app" remove --id "$id" --delete-remote-files
[ ! -e "$w/remote/.yahui" ]
exec 3>&-
for _ in $(seq 1 50); do kill -0 "$hub_pid" 2>/dev/null || break; sleep 0.1; done
! kill -0 "$hub_pid" 2>/dev/null
kill "$herdr_pid" 2>/dev/null || true
echo "OK: $("$gw" --version) as hub, bridge and source; added, online, removed with its files; the hub ended with its stdin"
