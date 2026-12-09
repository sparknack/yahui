# The Yahui relay: the static Linux gateway (musl) and nothing else.
# `yahui-gateway` must sit next to this file (the Mac's `relay prepare
# --kind selfhost` puts it there). BASE=scratch needs a static binary;
# test-local.sh passes a glibc base for a development build.
ARG BASE=scratch
FROM ${BASE}
COPY --chmod=0755 yahui-gateway /yahui-gateway
# Not root. docker-compose.yml runs it as the owner of config/credentials.
USER 10001:10001
EXPOSE 8787
ENTRYPOINT ["/yahui-gateway", "relay", "serve"]
CMD ["--listen", "0.0.0.0:8787", "--credentials-file", "/config/credentials", "--trust-proxy"]
