#!/usr/bin/env bash
# Brings the self-hosted relay kit up on this computer with Docker (the
# relay and Caddy, as on a server) and runs Yahui's relay tests through it:
# HTTPS from Caddy's internal CA for a test hostname (default localhost),
# published on 127.0.0.1:${PORT:-8443}. No public IP, no real domain, no
# Cloudflare. The test-only trust root reaches the (debug) test builds via
# YAHUI_RELAY_TEST_CA; release builds never read it.
#
#   relay/selfhost/test-local.sh [--binary PATH] [--keep]
#
# --binary: the Linux gateway to put in the image. Default: on Linux a
#   debug build of this checkout (glibc: the image gets a Debian base);
#   elsewhere the musl gateway the Mac app carries must be given
#   (yahui-gateway-linux-<arch>, static: the kit's scratch image).
# --keep: leave the stack running (docker compose -p yahui-relay-test …).
# The kit is written to the fixed /tmp/yahui-relay-selfhost-test (removed by
# that literal path at the end); a run refuses while it exists (a kept stack).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
binary=""
keep=0
while [ $# -gt 0 ]; do
	case "$1" in
		--binary) binary=$2; shift 2 ;;
		--keep) keep=1; shift ;;
		*) echo "unknown option $1" >&2; exit 2 ;;
	esac
done
host=${YAHUI_SELFHOST_TEST_HOST:-localhost}
port=${PORT:-8443}
project=yahui-relay-test

command -v docker >/dev/null || { echo "docker is not installed" >&2; exit 1; }
docker info >/dev/null 2>&1 || { echo "the Docker daemon is not running" >&2; exit 1; }

base=scratch
if [ -z "$binary" ]; then
	if [ "$(uname -s)" != Linux ]; then
		echo "give --binary <the Mac app's yahui-gateway-linux-$(uname -m | sed 's/arm64/aarch64/')>" >&2
		exit 2
	fi
	(cd "$repo/core" && cargo build -p yahui-gateway)
	binary="${CARGO_TARGET_DIR:-$repo/core/target}/debug/yahui-gateway"
fi
if file -L "$binary" 2>/dev/null | grep -q 'dynamically linked'; then
	base=debian:stable-slim
fi

mkdir /tmp/yahui-relay-selfhost-test || { echo "/tmp/yahui-relay-selfhost-test exists (a kept stack?): cd there, docker compose -p $project down --volumes --rmi local, then rm -rf /tmp/yahui-relay-selfhost-test" >&2; exit 1; }
work=/tmp/yahui-relay-selfhost-test
down() {
	if [ "$keep" = 0 ]; then
		(cd "$work" && docker compose -p "$project" down --volumes --rmi local >/dev/null 2>&1) || true
		rm -rf /tmp/yahui-relay-selfhost-test
	else
		echo "left running: cd $work && docker compose -p $project down --volumes --rmi local"
	fi
}
trap down EXIT

# The kit as the Mac writes it, with a fresh credential (only its hash in
# the kit) and the test hostname.
cp "$here"/Dockerfile "$here"/docker-compose.yml "$here"/Caddyfile "$here"/start.sh "$here"/relay.env.example "$work"/
cp "$binary" "$work/yahui-gateway"
mkdir -p "$work/config"
token=$(head -c 32 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n' | cut -c1-43)
if command -v sha256sum >/dev/null; then
	hash=$(printf %s "$token" | sha256sum | cut -d' ' -f1)
else
	hash=$(printf %s "$token" | shasum -a 256 | cut -d' ' -f1)
fi
printf '%s\n' "$hash" > "$work/config/credentials"
sed "s/^RELAY_DOMAIN=.*/RELAY_DOMAIN=$host/" "$here/relay.env.example" > "$work/relay.env"
# Test only: Caddy's internal CA for the test hostname (instead of ACME),
# no trust store to install into, HTTPS on a loopback port, the image's
# base for the binary given.
awk '!done && $0 == "{" { print; print "\tlocal_certs"; print "\tskip_install_trust"; done = 1; next } { print }' \
	"$here/Caddyfile" > "$work/Caddyfile"
cat > "$work/docker-compose.override.yml" <<EOF
services:
  relay:
    build:
      context: .
      args:
        BASE: $base
  caddy:
    ports: !override
      - "127.0.0.1:$port:443"
EOF

echo "== starting the kit ($base base) in $work"
(cd "$work" && COMPOSE_PROJECT_NAME=$project ./start.sh)

url="https://$host:$port"
echo "== waiting for $url"
ca="$work/caddy-root.crt"
for _ in $(seq 1 60); do
	if (cd "$work" && docker compose -p "$project" cp caddy:/data/caddy/pki/authorities/local/root.crt "$ca") >/dev/null 2>&1 &&
		curl -s --cacert "$ca" -o /dev/null "$url/v1/check"; then
		break
	fi
	sleep 1
done
code=$(curl -s --cacert "$ca" -o /dev/null -w '%{http_code}' "$url/v1/check")
[ "$code" = 401 ] || { echo "expected 401 without the credential, got $code" >&2; exit 1; }
code=$(curl -s --cacert "$ca" -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" "$url/v1/check")
[ "$code" = 204 ] || { echo "expected 204 with the credential, got $code" >&2; exit 1; }
code=$(curl -s --cacert "$ca" -o /dev/null -w '%{http_code}' "$url/")
[ "$code" = 404 ] || { echo "expected a bare 404 elsewhere, got $code" >&2; exit 1; }
(cd "$work" && docker compose -p "$project" ps)

echo "== Yahui's relay tests through $url"
export YAHUI_TEST_WORKER_URL="$url" YAHUI_TEST_WORKER_TOKEN="$token" YAHUI_RELAY_TEST_CA="$ca"
cd "$repo/core"
cargo test -p yahui-relay --test worker
cargo test -p yahui-hub --test relay through_the_local_worker
cargo test -p yahui-gateway --test relay the_same_through_the_local_worker

echo "== rotation through the credentials file (no restart)"
new=$(head -c 32 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n' | cut -c1-43)
if command -v sha256sum >/dev/null; then
	newhash=$(printf %s "$new" | sha256sum | cut -d' ' -f1)
else
	newhash=$(printf %s "$new" | shasum -a 256 | cut -d' ' -f1)
fi
printf '%s\n' "$newhash" "$hash" | (cd "$work" && cat > config/credentials)
for _ in $(seq 1 20); do
	code=$(curl -s --cacert "$ca" -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $new" "$url/v1/check")
	[ "$code" = 204 ] && break
	sleep 0.5
done
[ "$code" = 204 ] || { echo "the new credential was not taken" >&2; exit 1; }
printf '%s\n' "$newhash" | (cd "$work" && cat > config/credentials)
for _ in $(seq 1 20); do
	code=$(curl -s --cacert "$ca" -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $token" "$url/v1/check")
	[ "$code" = 401 ] && break
	sleep 0.5
done
[ "$code" = 401 ] || { echo "the old credential was not retired" >&2; exit 1; }
(cd "$work" && docker compose -p "$project" logs relay | tail -n 20)
echo "== all passed"
