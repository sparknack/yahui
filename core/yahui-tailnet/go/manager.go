package main

import (
	"errors"
	"sync"
	"time"

	"tailscale.com/ipn"
)

// After a wake, a node that was running when the wake arrived and is
// neither running nor waiting for the user this much later is replaced. A
// variable so that tests can shorten it.
var wakeCheckDelay = 5 * time.Second

// config is what yt_start was given; a replacement node gets the same.
type config struct {
	dir, hostname, controlURL string
}

// node is one started node as the manager drives it: *tsNode in the
// library, a fake in tests. Of these, the manager calls only retire with
// its lock held.
type node interface {
	watch()        // publishes the node's status until it is retired
	state() string // the backend's state now, asked of it
	rebind()       // rebinds its sockets and looks at the links again
	retire()       // stops its writes to the state directory and its watcher
	close()        // closes the server; can block for minutes
	login() error
	logout() error
	dial(host string, port uint16, timeout time.Duration) (int, error)
}

// manager owns the process's one node. Its lock is never held across a
// node's creation or close, so stop, wake, status and wait never wait for
// either; calls take effect in the order they were made.
type manager struct {
	open func(*manager, config) (node, error)
	hub  *statusHub

	mu       sync.Mutex
	created  *sync.Cond // broadcast when a creation ends
	cfg      *config    // from start to stop: the node is wanted
	cur      node       // nil while off or while a node is created
	creating bool       // a node is being created; never two at once
	epoch    uint64     // advanced by stop: a creation begun before it is discarded
	closing  int        // servers still closing
	check    *wakeCheck // the pending check after a wake; its node is cur
}

// wakeCheck looks at a node wakeCheckDelay after a wake.
type wakeCheck struct {
	n     node
	timer *time.Timer
}

func newManager(open func(*manager, config) (node, error)) *manager {
	m := &manager{open: open, hub: newStatusHub()}
	m.created = sync.NewCond(&m.mu)
	return m
}

var mgr = newManager(openNode)

func (m *manager) current() node {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.cur
}

// start creates the node unless there is one, and returns once it is set
// up locally. A creation in flight (another start, a replacement) is waited
// for first.
func (m *manager) start(dir, hostname, controlURL string) error {
	if dir == "" || hostname == "" {
		return errors.New("dir and hostname are required")
	}
	if controlURL == "" {
		// Named explicitly, so tsnet never falls back to TS_CONTROL_URL.
		controlURL = ipn.DefaultControlURL
	}
	cfg := config{dir: dir, hostname: hostname, controlURL: controlURL}
	m.mu.Lock()
	for m.creating {
		m.created.Wait()
	}
	if m.cur != nil {
		m.mu.Unlock()
		return nil
	}
	m.cfg = &cfg
	epoch := m.beginLocked()
	m.mu.Unlock()
	return m.create(cfg, epoch)
}

// beginLocked marks a creation as begun and returns its epoch.
func (m *manager) beginLocked() uint64 {
	m.creating = true
	m.hub.set(status{State: stateStarting})
	return m.epoch
}

// create opens a node and puts it in use, unless the manager was stopped
// meanwhile. When the node cannot be opened the configuration stays, so the
// next wake or start tries again, and the status says why.
func (m *manager) create(cfg config, epoch uint64) error {
	n, err := m.open(m, cfg)
	m.mu.Lock()
	defer m.mu.Unlock()
	m.creating = false
	m.created.Broadcast()
	stopped := m.epoch != epoch
	switch {
	case err != nil:
		if !stopped {
			m.hub.set(status{State: stateOff, Error: err.Error()})
		}
		return err
	case stopped:
		m.closeLocked(n)
	default:
		m.cur = n
		go n.watch()
	}
	return nil
}

// stop turns the node off at once; its server is closed in the background.
func (m *manager) stop() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.cfg = nil
	m.epoch++
	m.cancelCheckLocked()
	if m.cur != nil {
		m.closeLocked(m.cur)
		m.cur = nil
	}
	m.hub.set(status{State: stateOff})
}

// closeLocked retires n and closes it in the background, never waited for:
// after an iOS suspension a close can block for minutes. Retiring waits at
// most for one write of the state file.
func (m *manager) closeLocked(n node) {
	n.retire()
	m.closing++
	go func() {
		n.close()
		m.mu.Lock()
		m.closing--
		m.mu.Unlock()
	}()
}

// replace puts a new node on the same state directory in old's place, if
// old is still the node.
func (m *manager) replace(old node) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if old != nil && m.cur == old {
		m.replaceLocked()
	}
}

// replaceLocked retires the current node before its replacement opens the
// state directory, and creates the replacement in the background.
func (m *manager) replaceLocked() {
	m.cancelCheckLocked()
	m.closeLocked(m.cur)
	m.cur = nil
	cfg := *m.cfg
	go m.create(cfg, m.beginLocked())
}

// publish makes s the status, if n is still the node.
func (m *manager) publish(n node, s status) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.cur == n {
		m.hub.set(s)
	}
}

// wakeNode tells the node to rebind its sockets and look at the links
// again. A node that was running is checked wakeCheckDelay after the last
// wake; one that was not (offline, waiting for the user) is never replaced,
// since a new node would fare no better. When the last creation failed, a
// wake creates a node again. Returns at once.
func (m *manager) wakeNode() {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.cfg == nil || m.creating {
		return
	}
	n := m.cur
	if n == nil {
		cfg := *m.cfg
		go m.create(cfg, m.beginLocked())
		return
	}
	go n.rebind()
	if m.check == nil && m.hub.get().State != stateRunning {
		return
	}
	m.cancelCheckLocked()
	c := &wakeCheck{n: n}
	c.timer = time.AfterFunc(wakeCheckDelay, func() { m.checkAfterWake(c) })
	m.check = c
}

func (m *manager) cancelCheckLocked() {
	if m.check != nil {
		m.check.timer.Stop()
		m.check = nil
	}
}

// checkAfterWake replaces the checked node when it has not recovered. While
// an old server is still closing it looks again later, so no more than one
// replaced server is ever closing.
func (m *manager) checkAfterWake(c *wakeCheck) {
	s := c.n.state()
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.check != c {
		return // stopped, replaced, or a later wake took over
	}
	switch {
	case s == stateRunning || s == stateNeedsLogin || s == stateNeedsApproval:
		m.check = nil
	case m.closing > 0:
		c.timer = time.AfterFunc(wakeCheckDelay, func() { m.checkAfterWake(c) })
	default:
		m.replaceLocked()
	}
}

func (m *manager) login() error {
	n := m.current()
	if n == nil {
		return errNotRunning
	}
	return n.login()
}

// logout signs the node out; it stays started and goes to needs_login.
func (m *manager) logout() error {
	n := m.current()
	if n == nil {
		return errNotRunning
	}
	return n.logout()
}

// dial connects to a peer's TCP port through the node and returns the
// caller's end of a socket pair. It never waits for a sign-in.
func (m *manager) dial(addr string, timeout time.Duration) (int, error) {
	if timeout <= 0 {
		return -1, errors.New("timeout must be positive")
	}
	host, port, err := splitAddr(addr)
	if err != nil {
		return -1, err
	}
	n := m.current()
	if n == nil {
		return -1, errNotRunning
	}
	return n.dial(host, port, timeout)
}
