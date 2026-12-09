#!/bin/sh
# Starts or updates the Yahui relay with Docker Compose (run in this folder,
# again after replacing yahui-gateway). Extra arguments go to `docker
# compose up`.
set -eu
cd "$(dirname "$0")"
if [ ! -f relay.env ]; then
	echo "relay.env is missing: cp relay.env.example relay.env and set RELAY_DOMAIN." >&2
	exit 1
fi
if [ ! -s config/credentials ]; then
	echo "config/credentials is missing (the Mac's relay prepare writes it)." >&2
	exit 1
fi
if [ ! -f yahui-gateway ]; then
	echo "yahui-gateway (the Linux gateway) is missing next to this script." >&2
	exit 1
fi
chmod 700 config
chmod 600 config/credentials
chmod 755 yahui-gateway
owner() { stat -c "%$1" config/credentials 2>/dev/null || stat -f "%$1" config/credentials; }
uid=$(owner u)
gid=$(owner g)
# The relay runs as the file's owner, never as root.
if [ "$uid" = 0 ]; then
	chown 10001:10001 config config/credentials
	uid=10001
	gid=10001
fi
RELAY_UID=$uid RELAY_GID=$gid exec docker compose up -d --build "$@"
