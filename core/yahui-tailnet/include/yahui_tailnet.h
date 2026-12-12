/*
 * The device's Tailscale node: libyahui_tailnet.a, built from
 * core/yahui-tailnet/go by apple/scripts/build-tailnet.sh
 * (docs/02-gateway/02.09-device-tailnet.md).
 *
 * One node per process. Every function may be called from any thread.
 * A returned char * is allocated with malloc and released with yt_free:
 * an error message (NULL on success), or the status JSON of yt_status.
 */
#ifndef YAHUI_TAILNET_H
#define YAHUI_TAILNET_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Starts the node with its state in dir (created when missing) under
 * hostname, against the control server at control_url ("" is Tailscale's).
 * Returns once the node is set up locally, without waiting for the network
 * or a sign-in; the status says how far it gets. Does nothing when the node
 * is started already (once a start or replacement in progress has ended). */
char *yt_start(const char *dir, const char *hostname, const char *control_url);

/* Stops the node and returns at once: the status is "off" and dials fail
 * from now on; the node is closed in the background. Its identity stays in
 * dir, so a later yt_start needs no new sign-in. */
void yt_stop(void);

/* The status as one JSON object:
 *   {"seq":1,"state":"off","auth_url":"","tailnet":"","name":"",
 *    "addresses":[],"key_expiry":"","error":""}
 * state: off, starting, needs_login, needs_approval or running.
 * auth_url only in needs_login. tailnet (the MagicDNS domain), name (the
 * node's MagicDNS name), addresses and key_expiry (RFC 3339, "" when the
 * key does not expire) only in needs_approval and running. error: the
 * node's own last failure, "" when none. seq grows with every change. */
char *yt_status(void);

/* Blocks until the status's seq differs from seen or timeout_ms has passed,
 * and returns the seq then. */
int64_t yt_wait(int64_t seen, int32_t timeout_ms);

/* Asks the control server for a sign-in URL (it appears as auth_url). The
 * node asks for one by itself when it comes to need a sign-in (at the first
 * start, after a sign-out, after its key expired), so this is for a new URL
 * on the user's request. */
char *yt_login(void);

/* Signs the node out. It stays started, in needs_login. */
char *yt_logout(void);

/* Opens a TCP connection through the tailnet to addr ("host:port"; host is
 * a peer's Tailscale address, its MagicDNS name, or the short name of a peer
 * in the node's own tailnet), within timeout_ms (> 0). Errors include
 * "not_running" (the node is not running; it never waits for a sign-in)
 * and "not_a_peer" (host is not a peer of this node; nothing else is ever
 * dialled).
 * On success *fd is the caller's end of an AF_UNIX stream socket pair:
 * blocking, close-on-exec, SO_NOSIGPIPE, owned by the caller. shutdown(fd,
 * SHUT_WR) ends the sending half of the connection; close(fd) ends the
 * whole connection. When the peer ends its sending half, reads return 0.
 * On failure *fd is -1. */
char *yt_dial(const char *addr, int32_t timeout_ms, int *fd);

/* Tells the node that the app has come back to the foreground or the
 * network may have changed. Returns at once. When the node was running and
 * is neither running nor waiting for the user 5 s later, it is replaced by
 * a fresh one on the same state. When the last start or replacement failed
 * (state "off" with an error, before any yt_stop), a node is started
 * again. */
void yt_wake(void);

/* Releases a string returned by the functions above; NULL is allowed. */
void yt_free(char *p);

#ifdef __cplusplus
}
#endif

#endif
