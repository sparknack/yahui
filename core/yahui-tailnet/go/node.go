package main

import (
	"context"
	"errors"
	"fmt"
	"net/netip"
	"os"
	"path/filepath"
	"sync"
	"time"

	"tailscale.com/client/local"
	"tailscale.com/ipn"
	"tailscale.com/ipn/store"
	"tailscale.com/tsnet"
	"tailscale.com/types/logger"
	"tailscale.com/wgengine/netstack"
)

const (
	// A node that waits for a sign-in and still has no sign-in URL this
	// long after one was asked for asks once more.
	loginGrace = 15 * time.Second
	// tsnet's own name for its state file in Dir.
	stateFileName = "tailscaled.state"
)

// prefs are the preferences tsnet applies when it starts a node. A sign-out
// replaces the backend's profile with a blank one, so they are applied
// again after it.
func (c config) prefs() *ipn.Prefs {
	p := ipn.NewPrefs()
	p.Hostname = c.hostname
	p.ControlURL = c.controlURL
	p.WantRunning = true
	return p
}

// tsNode is a node on a tsnet.Server.
type tsNode struct {
	m      *manager
	cfg    config
	srv    *tsnet.Server
	lc     *local.Client
	store  *gatedStore
	ctx    context.Context // done once the node is retired
	cancel context.CancelFunc

	opMu sync.Mutex // serializes sign-in and sign-out

	mu      sync.Mutex // held across a refresh, so statuses are published in order
	last    status     // last status built from the backend (Seq and Error unset)
	lastErr string
	signIn  signIn
}

func openNode(m *manager, cfg config) (node, error) {
	if err := os.MkdirAll(cfg.dir, 0o700); err != nil {
		return nil, err
	}
	fs, err := store.New(logger.Discard, filepath.Join(cfg.dir, stateFileName))
	if err != nil {
		return nil, err
	}
	gs := &gatedStore{inner: fs}
	srv := &tsnet.Server{
		Dir:        cfg.dir,
		Hostname:   cfg.hostname,
		ControlURL: cfg.controlURL,
		Store:      gs,
		Logf:       logger.Discard,
		UserLogf:   logger.Discard,
	}
	if err := srv.Start(); err != nil {
		gs.retire()
		go srv.Close()
		return nil, err
	}
	lc, err := srv.LocalClient()
	if err != nil {
		gs.retire()
		go srv.Close()
		return nil, err
	}
	ctx, cancel := context.WithCancel(context.Background())
	n := &tsNode{
		m: m, cfg: cfg, srv: srv, lc: lc, store: gs, ctx: ctx, cancel: cancel,
		last: status{State: stateStarting},
	}
	// Start has asked for a sign-in URL if the node needs a sign-in.
	n.askedLocked()
	return n, nil
}

// retire stops the node's writes to the state directory and its watcher.
func (n *tsNode) retire() {
	n.store.retire()
	n.cancel()
}

func (n *tsNode) close() {
	n.srv.Close()
}

// watch follows the node's IPN bus and refreshes the status on every
// message, until the node is retired.
func (n *tsNode) watch() {
	for n.ctx.Err() == nil {
		w, err := n.lc.WatchIPNBus(n.ctx, ipn.NotifyInitialState)
		if err != nil {
			if n.ctx.Err() != nil {
				return
			}
			n.fail(err.Error())
			select {
			case <-n.ctx.Done():
			case <-time.After(time.Second):
			}
			continue
		}
		for {
			msg, err := w.Next()
			if err != nil {
				break
			}
			if msg.ErrMessage != nil {
				n.mu.Lock()
				n.lastErr = *msg.ErrMessage
				n.mu.Unlock()
			}
			n.refresh()
		}
		w.Close()
	}
}

// refresh reads the node's status, publishes it, and asks for a sign-in
// URL when signIn says that nobody else has.
func (n *tsNode) refresh() {
	n.mu.Lock()
	defer n.mu.Unlock()
	ctx, cancel := context.WithTimeout(n.ctx, 10*time.Second)
	st, err := n.lc.StatusWithoutPeers(ctx)
	cancel()
	if err != nil {
		if n.ctx.Err() != nil {
			return
		}
		n.lastErr = err.Error()
	} else {
		s := statusOf(st)
		if s.State == stateRunning && n.last.State != stateRunning {
			n.lastErr = ""
		}
		n.last = s
		if n.signIn.observe(st.BackendState, st.AuthURL != "", time.Now()) {
			n.armGraceLocked()
			go n.askLogin()
		}
	}
	s := n.last
	s.Error = n.lastErr
	n.m.publish(n, s)
}

// askedLocked records that a sign-in URL has just been asked for.
func (n *tsNode) askedLocked() {
	n.signIn.asked = time.Now()
	n.armGraceLocked()
}

// armGraceLocked looks at the node again once the grace after an ask is
// over, in case no URL has come and nothing else refreshes the status.
func (n *tsNode) armGraceLocked() {
	time.AfterFunc(loginGrace, n.refresh)
}

func (n *tsNode) askLogin() {
	ctx, cancel := context.WithTimeout(n.ctx, 10*time.Second)
	defer cancel()
	if err := n.lc.StartLoginInteractive(ctx); err != nil && n.ctx.Err() == nil {
		n.fail(err.Error())
	}
}

// fail records a failure of the node and publishes it.
func (n *tsNode) fail(msg string) {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.lastErr = msg
	s := n.last
	s.Error = msg
	n.m.publish(n, s)
}

// state asks the backend for its state; a backend that does not answer in
// time counts as starting.
func (n *tsNode) state() string {
	ctx, cancel := context.WithTimeout(n.ctx, 2*time.Second)
	defer cancel()
	st, err := n.lc.StatusWithoutPeers(ctx)
	if err != nil {
		return stateStarting
	}
	return stateOf(st.BackendState, len(st.TailscaleIPs) > 0)
}

// rebind makes the network monitor look at the links again and magicsock
// rebind its UDP sockets and reset its DERP connections.
func (n *tsNode) rebind() {
	if n.ctx.Err() != nil {
		return
	}
	sys := n.srv.Sys()
	if nm, ok := sys.NetMon.GetOK(); ok {
		nm.InjectEvent()
	}
	if mc, ok := sys.MagicSock.GetOK(); ok {
		mc.Rebind()
		mc.ReSTUN("wake")
	}
}

func (n *tsNode) login() error {
	n.opMu.Lock()
	defer n.opMu.Unlock()
	// Recorded first, so that the watcher does not ask as well.
	n.mu.Lock()
	n.askedLocked()
	n.mu.Unlock()
	ctx, cancel := context.WithTimeout(n.ctx, 10*time.Second)
	defer cancel()
	return n.lc.StartLoginInteractive(ctx)
}

func (n *tsNode) logout() error {
	n.opMu.Lock()
	defer n.opMu.Unlock()
	n.mu.Lock()
	n.signIn.paused = true
	n.mu.Unlock()

	ctx, cancel := context.WithTimeout(n.ctx, 20*time.Second)
	defer cancel()
	err := n.lc.Logout(ctx)
	// Logout leaves a blank profile: Tailscale's control server, no host
	// name, not running. Until the preferences are back, no sign-in URL may
	// be asked for (it would come from the wrong server). This also undoes
	// a failed Logout, which has already stopped the node.
	if serr := n.lc.Start(ctx, ipn.Options{UpdatePrefs: n.cfg.prefs()}); serr != nil {
		// Sign-in stays paused on this backend; a new node applies the
		// preferences when it starts.
		n.m.replace(n)
		return errors.Join(err, serr)
	}
	// Nobody has asked for a sign-in URL on the restored profile: the
	// refresh below does.
	n.mu.Lock()
	n.signIn = signIn{}
	n.mu.Unlock()
	n.refresh()
	return err
}

func (n *tsNode) dial(host string, port uint16, timeout time.Duration) (int, error) {
	ctx, cancel := context.WithTimeout(n.ctx, timeout)
	defer cancel()
	st, err := n.lc.Status(ctx)
	if err != nil {
		if n.ctx.Err() != nil {
			return -1, errNotRunning
		}
		return -1, err
	}
	if stateOf(st.BackendState, len(st.TailscaleIPs) > 0) != stateRunning {
		return -1, errNotRunning
	}
	dst, err := resolvePeer(host, magicDNSSuffix(st), peersOf(st))
	if err != nil {
		return -1, err
	}
	src, ok := sourceFor(st.TailscaleIPs, dst)
	if !ok {
		return -1, fmt.Errorf("the node has no address of the family of %v", dst)
	}
	// Straight into the node's TCP/IP stack: its packets can only leave
	// through WireGuard to a peer, never through a system route.
	ns, ok := n.srv.Sys().Netstack.GetOK()
	if !ok {
		return -1, errNotRunning
	}
	impl, ok := ns.(*netstack.Impl)
	if !ok {
		return -1, errors.New("unexpected netstack implementation")
	}
	c, err := impl.DialContextTCPWithBind(ctx, src, netip.AddrPortFrom(dst, port))
	if err != nil {
		return -1, err
	}
	fd, _, err := splice(c)
	return fd, err
}

// signIn decides when the node asks for a sign-in URL itself. A second ask
// before the first has brought a URL starts a new registration and
// abandons the first, so the node asks only when nobody has: tsnet asks
// when the node needs a sign-in at start, and yt_login asks; the node asks
// after a sign-out, when it comes to need a sign-in later (its key expired,
// it was removed from the tailnet), and once more when still no URL has
// come loginGrace after the last ask.
type signIn struct {
	asked   time.Time // the last ask while waiting for a sign-in; zero: none
	retried bool      // the ask after loginGrace was made
	paused  bool      // during a sign-out: the backend has a blank profile
}

// observe takes the backend's state and whether it has a sign-in URL, and
// reports whether to ask for one now; the ask is then recorded.
func (l *signIn) observe(backend string, haveURL bool, now time.Time) bool {
	switch {
	case backend != "NeedsLogin":
		l.asked, l.retried = time.Time{}, false
		return false
	case haveURL || l.paused:
		return false
	case l.asked.IsZero():
	case !l.retried && now.Sub(l.asked) >= loginGrace:
		l.retried = true
	default:
		return false
	}
	l.asked = now
	return true
}
