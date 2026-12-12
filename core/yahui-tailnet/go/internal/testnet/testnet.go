// Package testnet runs a tailnet on loopback for tests: Tailscale's test
// control server with its own DERP relay and STUN server, and a helper node
// that forwards a tailnet port to a local TCP address. Nothing in it talks
// to a Tailscale service; the control server hands out only the local
// relay.
package testnet

import (
	"context"
	"crypto/tls"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"tailscale.com/derp/derpserver"
	"tailscale.com/ipn/store/mem"
	"tailscale.com/net/stun"
	"tailscale.com/tailcfg"
	"tailscale.com/tsnet"
	"tailscale.com/tstest/integration/testcontrol"
	"tailscale.com/types/key"
	"tailscale.com/types/logger"
)

// Domain is the test tailnet's MagicDNS domain.
const Domain = "example.ts.net"

// HelperHostname is the helper node's host name; its MagicDNS name is
// HelperHostname + "." + Domain.
const HelperHostname = "machine-a"

// Config describes a test network.
type Config struct {
	Dir     string      // the helper node's state goes in Dir/helper
	Forward string      // host:port that every connection to the helper is forwarded to
	Port    uint16      // the helper's tailnet port
	Login   bool        // nodes other than the helper must sign in
	Logf    logger.Logf // logs of the control server, the relay and the helper
}

// Net is a running test network.
type Net struct {
	ControlURL string // http://127.0.0.1:N
	Address    string // the helper's tailnet IPv4 address and port
	Name       string // the helper's MagicDNS name and port, "" without one

	control *testcontrol.Server
	closers []func()
}

// Start brings the network up and returns once the helper is in the
// tailnet and listening.
func Start(ctx context.Context, cfg Config) (_ *Net, err error) {
	if cfg.Logf == nil {
		cfg.Logf = logger.Discard
	}
	if cfg.Port == 0 {
		return nil, errors.New("port is zero")
	}
	if _, _, err := net.SplitHostPort(cfg.Forward); err != nil {
		return nil, fmt.Errorf("forward address: %w", err)
	}
	n := &Net{}
	defer func() {
		if err != nil {
			n.Close()
		}
	}()

	stunPort, err := n.startSTUN()
	if err != nil {
		return nil, err
	}
	derpPort, err := n.startDERP(cfg.Logf)
	if err != nil {
		return nil, err
	}
	n.control = &testcontrol.Server{
		DERPMap:        derpMap(stunPort, derpPort),
		DNSConfig:      &tailcfg.DNSConfig{Proxied: true},
		MagicDNSDomain: Domain,
		RequireAuth:    cfg.Login,
		Logf:           cfg.Logf,
	}
	hs := httptest.NewUnstartedServer(http.HandlerFunc(n.serveControl))
	n.control.HTTPTestServer = hs
	hs.Config.ErrorLog = logger.StdLogger(cfg.Logf)
	hs.Start()
	n.closers = append(n.closers, hs.Close)
	n.ControlURL = hs.URL

	helper := &tsnet.Server{
		Dir:        filepath.Join(cfg.Dir, "helper"),
		Hostname:   HelperHostname,
		ControlURL: n.ControlURL,
		Store:      new(mem.Store),
		Ephemeral:  true,
		Logf:       logger.Discard,
		UserLogf:   logger.WithPrefix(cfg.Logf, "helper: "),
	}
	if err := helper.Start(); err != nil {
		return nil, fmt.Errorf("helper: %w", err)
	}
	n.closers = append(n.closers, func() { helper.Close() })
	ip4, name, err := n.awaitHelper(ctx, helper)
	if err != nil {
		return nil, err
	}
	ln, err := helper.Listen("tcp", fmt.Sprintf(":%d", cfg.Port))
	if err != nil {
		return nil, fmt.Errorf("helper listen: %w", err)
	}
	n.closers = append(n.closers, func() { ln.Close() })
	go forwardAll(ln, cfg.Forward, cfg.Logf)

	n.Address = netip.AddrPortFrom(ip4, cfg.Port).String()
	if name != "" {
		n.Name = net.JoinHostPort(name, fmt.Sprint(cfg.Port))
	}
	return n, nil
}

// Nodes is the number of node keys that have registered with the control
// server, the helper's included.
func (n *Net) Nodes() int {
	return n.control.NumNodes()
}

// Close stops everything, the latest started first.
func (n *Net) Close() {
	for i := len(n.closers) - 1; i >= 0; i-- {
		n.closers[i]()
	}
	n.closers = nil
}

// serveControl serves the control server's own paths, and completes a
// sign-in when its URL is opened. Anything else is not found (the test
// control server panics on paths it does not know).
func (n *Net) serveControl(w http.ResponseWriter, r *http.Request) {
	p := r.URL.Path
	switch {
	case strings.HasPrefix(p, "/auth/"):
		if !n.control.CompleteAuth(p) {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		io.WriteString(w, "<!DOCTYPE html><title>Signed in</title><p>Signed in to the test tailnet.</p>\n")
	case p == "/key", p == "/ts2021", p == "/generate_204",
		strings.HasPrefix(p, "/machine/"), strings.HasPrefix(p, "/c2n/"):
		n.control.ServeHTTP(w, r)
	default:
		http.NotFound(w, r)
	}
}

// awaitHelper waits until the helper runs and has an IPv4 address,
// completing its own sign-in when the network requires one.
func (n *Net) awaitHelper(ctx context.Context, s *tsnet.Server) (netip.Addr, string, error) {
	lc, err := s.LocalClient()
	if err != nil {
		return netip.Addr{}, "", err
	}
	ctx, cancel := context.WithTimeout(ctx, time.Minute)
	defer cancel()
	for {
		st, err := lc.StatusWithoutPeers(ctx)
		if err != nil {
			return netip.Addr{}, "", fmt.Errorf("helper status: %w", err)
		}
		if st.AuthURL != "" {
			n.control.CompleteAuth(st.AuthURL)
		}
		if st.BackendState == "Running" {
			for _, a := range st.TailscaleIPs {
				if a.Is4() {
					name := ""
					if st.Self != nil {
						name = strings.TrimSuffix(st.Self.DNSName, ".")
					}
					return a, name, nil
				}
			}
		}
		select {
		case <-ctx.Done():
			return netip.Addr{}, "", fmt.Errorf("helper did not start: %w (state %s)", ctx.Err(), st.BackendState)
		case <-time.After(50 * time.Millisecond):
		}
	}
}

func (n *Net) startSTUN() (int, error) {
	pc, err := net.ListenPacket("udp4", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	n.closers = append(n.closers, func() { pc.Close() })
	go func() {
		buf := make([]byte, 1500)
		for {
			nr, addr, err := pc.ReadFrom(buf)
			if err != nil {
				return
			}
			ua, ok := addr.(*net.UDPAddr)
			if !ok {
				continue
			}
			txid, err := stun.ParseBindingRequest(buf[:nr])
			if err != nil {
				continue
			}
			pc.WriteTo(stun.Response(txid, ua.AddrPort()), addr)
		}
	}()
	return pc.LocalAddr().(*net.UDPAddr).Port, nil
}

func (n *Net) startDERP(logf logger.Logf) (int, error) {
	d := derpserver.New(key.NewNode(), logf)
	n.closers = append(n.closers, func() { d.Close() })
	hs := httptest.NewUnstartedServer(derpserver.Handler(d))
	hs.Config.ErrorLog = logger.StdLogger(logf)
	// DERP upgrades an HTTP/1.1 connection.
	hs.Config.TLSNextProto = map[string]func(*http.Server, *tls.Conn, http.Handler){}
	hs.StartTLS()
	n.closers = append(n.closers, hs.Close)
	return hs.Listener.Addr().(*net.TCPAddr).Port, nil
}

func derpMap(stunPort, derpPort int) *tailcfg.DERPMap {
	return &tailcfg.DERPMap{
		Regions: map[tailcfg.DERPRegionID]*tailcfg.DERPRegion{
			1: {
				RegionID:   1,
				RegionCode: "test",
				RegionName: "Loopback",
				Nodes: []*tailcfg.DERPNode{{
					Name:             "1a",
					RegionID:         1,
					HostName:         "127.0.0.1",
					IPv4:             "127.0.0.1",
					IPv6:             "none",
					STUNPort:         stunPort,
					DERPPort:         derpPort,
					InsecureForTests: true,
					STUNTestIP:       "127.0.0.1",
				}},
			},
		},
		OmitDefaultRegions: true,
	}
}

// forwardAll forwards every connection accepted on ln to dst.
func forwardAll(ln net.Listener, dst string, logf logger.Logf) {
	for {
		c, err := ln.Accept()
		if err != nil {
			return
		}
		go func() {
			d, err := net.DialTimeout("tcp", dst, 10*time.Second)
			if err != nil {
				logf("forward: %v", err)
				c.Close()
				return
			}
			pipe(c, d)
		}()
	}
}

type closeWriter interface {
	CloseWrite() error
}

// pipe copies both ways, passes each end of stream on as a shutdown of the
// sending half, and closes both once both directions are done.
func pipe(a, b net.Conn) {
	var wg sync.WaitGroup
	wg.Add(2)
	cp := func(dst, src net.Conn) {
		defer wg.Done()
		if _, err := io.Copy(dst, src); err != nil {
			a.Close()
			b.Close()
			return
		}
		if cw, ok := dst.(closeWriter); ok {
			cw.CloseWrite()
		} else {
			dst.Close()
		}
	}
	go cp(a, b)
	go cp(b, a)
	wg.Wait()
	a.Close()
	b.Close()
}
