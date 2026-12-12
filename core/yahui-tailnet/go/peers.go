package main

import (
	"errors"
	"fmt"
	"net"
	"net/netip"
	"strconv"
	"strings"

	"tailscale.com/ipn/ipnstate"
)

// Error words the caller tells apart from other dial failures.
var (
	errNotAPeer   = errors.New("not_a_peer")
	errNotRunning = errors.New("not_running")
)

// peer is a node of the tailnet as the dialler sees it.
type peer struct {
	name  string // MagicDNS name, lower case, no trailing dot
	addrs []netip.Addr
}

// peersOf lists the peers of the current netmap.
func peersOf(st *ipnstate.Status) []peer {
	out := make([]peer, 0, len(st.Peer))
	for _, ps := range st.Peer {
		out = append(out, peer{
			name:  strings.ToLower(strings.TrimSuffix(ps.DNSName, ".")),
			addrs: ps.TailscaleIPs,
		})
	}
	return out
}

// magicDNSSuffix is the tailnet's MagicDNS domain, lower case, no dots
// around it.
func magicDNSSuffix(st *ipnstate.Status) string {
	s := st.MagicDNSSuffix
	if st.CurrentTailnet != nil && st.CurrentTailnet.MagicDNSSuffix != "" {
		s = st.CurrentTailnet.MagicDNSSuffix
	}
	return strings.ToLower(strings.Trim(s, "."))
}

// splitAddr splits "host:port" (IPv6 literals in brackets) into a host and
// a numeric port.
func splitAddr(addr string) (string, uint16, error) {
	host, ps, err := net.SplitHostPort(addr)
	if err != nil {
		return "", 0, fmt.Errorf("bad address %q: %w", addr, err)
	}
	port, err := strconv.ParseUint(ps, 10, 16)
	if err != nil || port == 0 || host == "" {
		return "", 0, fmt.Errorf("bad address %q", addr)
	}
	return host, uint16(port), nil
}

// resolvePeer returns the address to dial for host, which must name a peer:
// an IP literal must be one of a peer's Tailscale addresses; a name must be
// a peer's MagicDNS name, or its first label when that peer is in the
// node's own MagicDNS domain (suffix). Nothing else is looked up anywhere,
// so a name can never reach the system's resolver. A name prefers the
// peer's IPv4 address.
func resolvePeer(host, suffix string, peers []peer) (netip.Addr, error) {
	if ip, err := netip.ParseAddr(host); err == nil {
		if ip.Zone() != "" {
			return netip.Addr{}, errNotAPeer
		}
		ip = ip.Unmap()
		for _, p := range peers {
			for _, a := range p.addrs {
				if a == ip {
					return ip, nil
				}
			}
		}
		return netip.Addr{}, errNotAPeer
	}
	name := strings.ToLower(strings.TrimSuffix(host, "."))
	if name == "" {
		return netip.Addr{}, errNotAPeer
	}
	full := name
	if !strings.Contains(name, ".") {
		if suffix == "" {
			return netip.Addr{}, errNotAPeer
		}
		full = name + "." + suffix
	}
	for _, p := range peers {
		if p.name != full || len(p.addrs) == 0 {
			continue
		}
		for _, a := range p.addrs {
			if a.Is4() {
				return a, nil
			}
		}
		return p.addrs[0], nil
	}
	return netip.Addr{}, errNotAPeer
}

// sourceFor returns the node's own address of dst's family.
func sourceFor(own []netip.Addr, dst netip.Addr) (netip.Addr, bool) {
	for _, a := range own {
		if a.Is4() == dst.Is4() {
			return a, true
		}
	}
	return netip.Addr{}, false
}
