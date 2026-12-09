#!/bin/sh
# Runs the relay Worker locally with Cloudflare's cf CLI (`cf dev`, which
# for this project delegates to Wrangler and runs workerd on this computer;
# no Cloudflare account, no login) and drives the Rust side through it:
# yahui-relay (splice, refusal), yahui-hub (a hub on the relay: same
# channel, refusals) and yahui-gateway (the Mac's hub, a machine's hub and
# a device: fallback to the relay, the machine kept with the Mac down, back
# to direct).
#
#   relay/cloudflare/test-local.sh
#
# Installs the pinned cf and Wrangler into relay/cloudflare/node_modules
# (`npm ci`) when they are not there. A random test credential is made for
# this run; the Worker gets only its SHA-256, from the environment. Scratch:
# the fixed /tmp/yahui-relay-cloudflare-test, made fresh and removed by that
# literal path.
set -eu

here="$(cd "$(dirname "$0")" && pwd)"
core="$here/../../core"
port="${PORT:-8799}"
rm -rf /tmp/yahui-relay-cloudflare-test
mkdir /tmp/yahui-relay-cloudflare-test
state=/tmp/yahui-relay-cloudflare-test
log="$state/cf-dev.log"
token="$(head -c 32 /dev/urandom | base64 | tr '+/' '-_' | tr -d '=\n')"
hash="$(printf %s "$token" | sha256sum | cut -d' ' -f1)"

cd "$here"
[ -x node_modules/.bin/cf ] || npm ci --no-audit --no-fund
CI=1 WRANGLER_SEND_METRICS=false RELAY_TOKEN_SHA256="$hash" \
    node_modules/.bin/cf dev --port "$port" --host 127.0.0.1 >"$log" 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null; pkill -P $pid 2>/dev/null; wait $pid 2>/dev/null; rm -rf /tmp/yahui-relay-cloudflare-test' EXIT INT TERM

i=0
until curl -fs "http://127.0.0.1:$port/v1/version" >/dev/null 2>&1; do
    i=$((i + 1))
    if [ $i -gt 120 ] || ! kill -0 $pid 2>/dev/null; then
        cat "$log" >&2
        echo "the local Worker did not start" >&2
        exit 1
    fi
    sleep 0.5
done
echo "local Worker (cf dev): $(curl -fs "http://127.0.0.1:$port/v1/version")"

export YAHUI_TEST_WORKER_URL="http://127.0.0.1:$port"
export YAHUI_TEST_WORKER_TOKEN="$token"
cd "$core"
cargo test -p yahui-relay --features test-server --test worker
cargo test -p yahui-hub --test relay through_the_local_worker
cargo build -p yahui-gateway
cargo test -p yahui-gateway --test relay the_same_through_the_local_worker
