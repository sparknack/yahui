package main

import (
	"errors"
	"net/netip"
	"testing"

	"tailscale.com/ipn/ipnstate"
	"tailscale.com/types/key"
)

func addrs(ss ...string) []netip.Addr {
	var out []netip.Addr
	for _, s := range ss {
		out = append(out, netip.MustParseAddr(s))
	}
	return out
}

func TestSplitAddr(t *testing.T) {
	for _, tc := range []struct {
		in   string
		host string
		port uint16
		ok   bool
	}{
		{"100.64.0.1:7443", "100.64.0.1", 7443, true},
		{"[fd7a:115c:a1e0::1]:7443", "fd7a:115c:a1e0::1", 7443, true},
		{"machine-a.example.ts.net:7443", "machine-a.example.ts.net", 7443, true},
		{"machine-a:1", "machine-a", 1, true},
		{"100.64.0.1", "", 0, false},
		{"100.64.0.1:0", "", 0, false},
		{"100.64.0.1:65536", "", 0, false},
		{"100.64.0.1:https", "", 0, false},
		{":7443", "", 0, false},
		{"fd7a:115c:a1e0::1:7443", "", 0, false},
	} {
		host, port, err := splitAddr(tc.in)
		if (err == nil) != tc.ok || host != tc.host || port != tc.port {
			t.Errorf("splitAddr(%q) = %q, %d, %v", tc.in, host, port, err)
		}
	}
}

func TestResolvePeer(t *testing.T) {
	peers := []peer{
		{name: "machine-a.example.ts.net", addrs: addrs("100.64.0.1", "fd7a:115c:a1e0::1")},
		{name: "machine-b.example.ts.net", addrs: addrs("fd7a:115c:a1e0::2")},
		{name: "machine-c.other.example.ts.net", addrs: addrs("100.64.0.3")}, // shared in from another tailnet
		{name: "", addrs: addrs("100.64.0.4")},
	}
	const suffix = "example.ts.net"
	for _, tc := range []struct {
		host string
		want string // "" = not_a_peer
	}{
		// IP literals: only peers' Tailscale addresses.
		{"100.64.0.1", "100.64.0.1"},
		{"fd7a:115c:a1e0::1", "fd7a:115c:a1e0::1"},
		{"::ffff:100.64.0.1", "100.64.0.1"},
		{"100.64.0.4", "100.64.0.4"},
		{"100.64.0.9", ""},          // in the tailnet range, not a peer
		{"192.168.1.10", ""},        // LAN
		{"127.0.0.1", ""},           // loopback
		{"fe80::1%en0", ""},         // with a zone
		{"fd7a:115c:a1e0::1%1", ""}, // with a zone
		// Names: MagicDNS names of peers only, IPv4 first.
		{"machine-a.example.ts.net", "100.64.0.1"},
		{"Machine-A.Example.TS.net.", "100.64.0.1"},
		{"machine-a", "100.64.0.1"},
		{"machine-b.example.ts.net", "fd7a:115c:a1e0::2"},
		{"machine-c.other.example.ts.net", "100.64.0.3"},
		{"machine-c", ""}, // short names only in the own domain
		{"machine-z.example.ts.net", ""},
		{"example.ts.net", ""},
		{"example.com", ""},
		{"localhost", ""},
		{".", ""},
		{"", ""},
	} {
		got, err := resolvePeer(tc.host, suffix, peers)
		if tc.want == "" {
			if !errors.Is(err, errNotAPeer) {
				t.Errorf("resolvePeer(%q) = %v, %v; want not_a_peer", tc.host, got, err)
			}
			continue
		}
		if err != nil || got != netip.MustParseAddr(tc.want) {
			t.Errorf("resolvePeer(%q) = %v, %v; want %s", tc.host, got, err, tc.want)
		}
	}

	// Without a MagicDNS domain, short names resolve to nothing.
	if _, err := resolvePeer("machine-a", "", peers); !errors.Is(err, errNotAPeer) {
		t.Errorf("short name without suffix: %v", err)
	}
	// No peers at all.
	if _, err := resolvePeer("100.64.0.1", suffix, nil); !errors.Is(err, errNotAPeer) {
		t.Errorf("no peers: %v", err)
	}
	if errNotAPeer.Error() != "not_a_peer" || errNotRunning.Error() != "not_running" {
		t.Error("error words changed")
	}
}

func TestPeersOf(t *testing.T) {
	st := &ipnstate.Status{
		MagicDNSSuffix: "example.ts.net",
		Peer: map[key.NodePublic]*ipnstate.PeerStatus{
			key.NewNode().Public(): {DNSName: "Machine-A.example.ts.net.", TailscaleIPs: addrs("100.64.0.1")},
		},
	}
	ps := peersOf(st)
	if len(ps) != 1 || ps[0].name != "machine-a.example.ts.net" || ps[0].addrs[0] != netip.MustParseAddr("100.64.0.1") {
		t.Errorf("peersOf = %+v", ps)
	}
	if got := magicDNSSuffix(st); got != "example.ts.net" {
		t.Errorf("suffix = %q", got)
	}
	st.CurrentTailnet = &ipnstate.TailnetStatus{MagicDNSSuffix: "Current.Example.TS.net."}
	if got := magicDNSSuffix(st); got != "current.example.ts.net" {
		t.Errorf("suffix = %q", got)
	}
}

func TestSourceFor(t *testing.T) {
	own := addrs("100.64.0.7", "fd7a:115c:a1e0::7")
	if a, ok := sourceFor(own, netip.MustParseAddr("100.64.0.1")); !ok || a != own[0] {
		t.Errorf("v4: %v %v", a, ok)
	}
	if a, ok := sourceFor(own, netip.MustParseAddr("fd7a:115c:a1e0::1")); !ok || a != own[1] {
		t.Errorf("v6: %v %v", a, ok)
	}
	if _, ok := sourceFor(own[:1], netip.MustParseAddr("fd7a:115c:a1e0::1")); ok {
		t.Error("v6 without an own v6 address")
	}
}
