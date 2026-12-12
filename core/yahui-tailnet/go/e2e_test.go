package main

// End-to-end tests against a test network on loopback (internal/testnet).
// They start a control server, a relay, nodes and listeners, so they run
// only with YAHUI_TAILNET_E2E=1:
//
//	cd core/yahui-tailnet/go && YAHUI_TAILNET_E2E=1 go test -tags "$(grep -v '^#' build-tags.txt | paste -sd, -)" -run E2E -v .

import (
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"os"
	"strings"
	"testing"
	"time"

	"yahui-tailnet/internal/testnet"
)

func needNet(t *testing.T) {
	t.Helper()
	if os.Getenv("YAHUI_TAILNET_E2E") != "1" {
		t.Skip("starts a test network on loopback; set YAHUI_TAILNET_E2E=1")
	}
}

// echoServer echoes every connection until the client ends its sending
// half, then ends its own.
func echoServer(t *testing.T) string {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ln.Close() })
	go func() {
		for {
			c, err := ln.Accept()
			if err != nil {
				return
			}
			go func() {
				defer c.Close()
				io.Copy(c, c)
				c.(*net.TCPConn).CloseWrite()
			}()
		}
	}()
	return ln.Addr().String()
}

func startNet(t *testing.T, login bool) (*testnet.Net, string) {
	t.Helper()
	echo := echoServer(t)
	tn, err := testnet.Start(context.Background(), testnet.Config{
		Dir: t.TempDir(), Forward: echo, Port: 7443, Login: login, Logf: t.Logf,
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(tn.Close)
	t.Cleanup(mgr.stop)
	return tn, echo
}

func awaitState(t *testing.T, want string, d time.Duration) status {
	t.Helper()
	deadline := time.Now().Add(d)
	for {
		s := mgr.hub.get()
		if s.State == want {
			return s
		}
		left := time.Until(deadline)
		if left <= 0 {
			t.Fatalf("state %q (error %q), want %q", s.State, s.Error, want)
		}
		mgr.hub.wait(s.Seq, left)
	}
}

func dialEcho(t *testing.T, addr string) {
	t.Helper()
	fd, err := mgr.dial(addr, 10*time.Second)
	if err != nil {
		t.Fatalf("dial %s: %v", addr, err)
	}
	f := os.NewFile(uintptr(fd), "dial")
	defer f.Close()
	c, err := net.FileConn(f)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	msg := "hello through " + addr
	if _, err := c.Write([]byte(msg)); err != nil {
		t.Fatal(err)
	}
	c.(*net.UnixConn).CloseWrite()
	c.SetReadDeadline(time.Now().Add(10 * time.Second))
	got, err := io.ReadAll(c)
	if err != nil || string(got) != msg {
		t.Fatalf("echo through %s: %q, %v", addr, got, err)
	}
}

func wantDialErr(t *testing.T, addr string, want error) {
	t.Helper()
	fd, err := mgr.dial(addr, 5*time.Second)
	if !errors.Is(err, want) {
		if err == nil {
			os.NewFile(uintptr(fd), "dial").Close()
		}
		t.Errorf("dial %s: %v, want %v", addr, err, want)
	}
}

func TestE2EDialAndLifecycle(t *testing.T) {
	needNet(t)
	tn, echo := startNet(t, false)
	dir := t.TempDir()
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil {
		t.Fatal(err)
	}
	s := awaitState(t, stateRunning, time.Minute)
	if s.Tailnet != testnet.Domain || !strings.HasSuffix(s.Name, "."+testnet.Domain) || len(s.Addresses) == 0 {
		t.Errorf("running status: %+v", s)
	}

	dialEcho(t, tn.Address)
	if tn.Name != "" {
		dialEcho(t, tn.Name)
		dialEcho(t, testnet.HelperHostname+":7443")
	}

	// Only peers: not the helper's local target, not a free tailnet
	// address, not the node itself, not an unknown name.
	wantDialErr(t, echo, errNotAPeer)
	wantDialErr(t, "localhost:"+echo[strings.LastIndex(echo, ":")+1:], errNotAPeer)
	wantDialErr(t, "100.64.0.250:7443", errNotAPeer)
	wantDialErr(t, net.JoinHostPort(s.Addresses[0], "7443"), errNotAPeer)
	wantDialErr(t, "machine-z."+testnet.Domain+":7443", errNotAPeer)

	// Started already: a no-op.
	n0 := mgr.current()
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil || mgr.current() != n0 {
		t.Fatalf("second start: %v", err)
	}

	// A wake on a running node changes nothing.
	mgr.wakeNode()
	time.Sleep(wakeCheckDelay + 2*time.Second)
	if mgr.current() != n0 {
		t.Fatal("a running node was replaced after a wake")
	}
	dialEcho(t, tn.Address)

	// A replacement on the same state directory keeps the identity.
	mgr.replace(n0)
	s2 := awaitState(t, stateRunning, time.Minute)
	if s2.Name != s.Name || strings.Join(s2.Addresses, ",") != strings.Join(s.Addresses, ",") {
		t.Errorf("identity changed across a replacement: %+v -> %+v", s, s2)
	}
	dialEcho(t, tn.Address)

	// Stop: off at once, no dials; start again: same identity, no sign-in.
	mgr.stop()
	if got := mgr.hub.get().State; got != stateOff {
		t.Fatalf("after stop: %s", got)
	}
	wantDialErr(t, tn.Address, errNotRunning)
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil {
		t.Fatal(err)
	}
	s3 := awaitState(t, stateRunning, time.Minute)
	if s3.Name != s.Name {
		t.Errorf("identity changed across stop and start: %q -> %q", s.Name, s3.Name)
	}
	dialEcho(t, tn.Address)
}

func completeSignIn(t *testing.T, controlURL string) {
	t.Helper()
	s := awaitState(t, stateNeedsLogin, time.Minute)
	deadline := time.Now().Add(time.Minute)
	for s.AuthURL == "" && time.Now().Before(deadline) {
		mgr.hub.wait(s.Seq, time.Until(deadline))
		s = mgr.hub.get()
	}
	if !strings.HasPrefix(s.AuthURL, controlURL+"/auth/") {
		t.Fatalf("sign-in URL %q is not from the test control server %s", s.AuthURL, controlURL)
	}
	res, err := http.Get(s.AuthURL)
	if err != nil {
		t.Fatal(err)
	}
	body, _ := io.ReadAll(res.Body)
	res.Body.Close()
	if res.StatusCode != http.StatusOK || !strings.Contains(string(body), "Signed in") {
		t.Fatalf("sign-in page: %d %q", res.StatusCode, body)
	}
}

func TestE2ELogin(t *testing.T) {
	needNet(t)
	tn, _ := startNet(t, true)
	dir := t.TempDir()
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil {
		t.Fatal(err)
	}
	wantDialErr(t, tn.Address, errNotRunning) // never waits for a sign-in
	completeSignIn(t, tn.ControlURL)
	awaitState(t, stateRunning, time.Minute)
	dialEcho(t, tn.Address)
	// One sign-in request at start: a second one would have registered a
	// second node key.
	if got := tn.Nodes(); got != 2 {
		t.Errorf("the control server has %d node keys, want 2 (the helper's and the node's)", got)
	}

	// Sign out: still started, needs a sign-in again, from the same
	// control server.
	if err := mgr.logout(); err != nil {
		t.Fatal(err)
	}
	if mgr.current() == nil {
		t.Fatal("sign-out stopped the node")
	}
	completeSignIn(t, tn.ControlURL)
	awaitState(t, stateRunning, time.Minute)
	dialEcho(t, tn.Address)

	// The sign-in is kept across stop and start.
	mgr.stop()
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil {
		t.Fatal(err)
	}
	awaitState(t, stateRunning, time.Minute)
}

// A node that cannot reach its control server is not running, and wakes
// (network changes) never replace it: a new node would fare no better.
func TestE2EWakeOffline(t *testing.T) {
	needNet(t)
	tn, _ := startNet(t, false)
	dir := t.TempDir()
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil {
		t.Fatal(err)
	}
	awaitState(t, stateRunning, time.Minute)
	mgr.stop()

	// Signed in, but the control server is gone: the node stays starting.
	tn.Close()
	if err := mgr.start(dir, "yahui-e2e", tn.ControlURL); err != nil {
		t.Fatal(err)
	}
	n0 := mgr.current()
	for range 3 {
		mgr.wakeNode()
		time.Sleep(time.Second)
	}
	time.Sleep(wakeCheckDelay + 2*time.Second)
	if mgr.current() != n0 {
		t.Fatal("a node that was not running was replaced after a wake")
	}
	if s := mgr.hub.get(); s.State != stateStarting {
		t.Errorf("offline node: %+v", s)
	}
}
