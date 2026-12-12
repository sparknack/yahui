package main

import (
	"errors"
	"sync"
	"testing"
	"time"
)

// fakeNode stands in for a tsnet node: its state is set by the test, and
// its close can be held.
type fakeNode struct {
	cfg  config
	hold chan struct{} // close blocks until it is closed; nil: returns at once

	mu      sync.Mutex
	st      string
	retired bool
	closed  bool
	rebinds int
}

func (f *fakeNode) watch() {}
func (f *fakeNode) state() string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.st
}
func (f *fakeNode) set(st string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.st = st
}
func (f *fakeNode) rebind() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.rebinds++
}
func (f *fakeNode) retire() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.retired = true
}
func (f *fakeNode) close() {
	if f.hold != nil {
		<-f.hold
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	f.closed = true
}
func (f *fakeNode) isClosed() bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.closed
}
func (f *fakeNode) login() error  { return nil }
func (f *fakeNode) logout() error { return nil }
func (f *fakeNode) dial(string, uint16, time.Duration) (int, error) {
	return -1, errors.New("fake")
}

// fakeNodes opens fakeNodes. An open blocks while hold is set, and fails
// while fail is set.
type fakeNodes struct {
	mu        sync.Mutex
	begun     int // opens begun
	opened    []*fakeNode
	hold      chan struct{}
	fail      error
	closeHold chan struct{} // the hold of every node opened
}

func (fs *fakeNodes) open(_ *manager, cfg config) (node, error) {
	fs.mu.Lock()
	fs.begun++
	hold, fail := fs.hold, fs.fail
	fs.mu.Unlock()
	if hold != nil {
		<-hold
	}
	if fail != nil {
		return nil, fail
	}
	fs.mu.Lock()
	defer fs.mu.Unlock()
	n := &fakeNode{cfg: cfg, st: stateStarting, hold: fs.closeHold}
	fs.opened = append(fs.opened, n)
	return n, nil
}

// setHold makes later opens block until hold is closed (nil: not at all).
func (fs *fakeNodes) setHold(hold chan struct{}) {
	fs.mu.Lock()
	defer fs.mu.Unlock()
	fs.hold = hold
}

func (fs *fakeNodes) setFail(err error) {
	fs.mu.Lock()
	defer fs.mu.Unlock()
	fs.fail = err
}

func (fs *fakeNodes) begunCount() int {
	fs.mu.Lock()
	defer fs.mu.Unlock()
	return fs.begun
}

func (fs *fakeNodes) count() int {
	fs.mu.Lock()
	defer fs.mu.Unlock()
	return len(fs.opened)
}

func (fs *fakeNodes) node(i int) *fakeNode {
	fs.mu.Lock()
	defer fs.mu.Unlock()
	return fs.opened[i]
}

func newTestManager(t *testing.T) (*manager, *fakeNodes) {
	t.Helper()
	old := wakeCheckDelay
	wakeCheckDelay = 30 * time.Millisecond
	fs := &fakeNodes{}
	m := newManager(fs.open)
	t.Cleanup(func() {
		m.stop()
		wakeCheckDelay = old
	})
	return m, fs
}

// startRunning starts m and publishes its node as running.
func startRunning(t *testing.T, m *manager, fs *fakeNodes) *fakeNode {
	t.Helper()
	if err := m.start("/Users/example/tailnet", "machine-a", ""); err != nil {
		t.Fatal(err)
	}
	n := m.current().(*fakeNode)
	n.set(stateRunning)
	m.publish(n, status{State: stateRunning, Addresses: []string{"100.64.0.7"}})
	return n
}

// newHold returns a channel that holds opens, and its release; the release
// also runs at the end of the test, so that a failed test does not hang.
func newHold(t *testing.T) (chan struct{}, func()) {
	hold := make(chan struct{})
	release := sync.OnceFunc(func() { close(hold) })
	t.Cleanup(release)
	return hold, release
}

// replaced waits until the manager uses the nth node opened (from 1).
func replaced(t *testing.T, m *manager, fs *fakeNodes, nth int) *fakeNode {
	t.Helper()
	eventually(t, "node in use", func() bool {
		return fs.count() == nth && m.current() == node(fs.node(nth-1))
	})
	return fs.node(nth - 1)
}

// within fails the test when f does not return within d.
func within(t *testing.T, d time.Duration, what string, f func()) {
	t.Helper()
	done := make(chan struct{})
	go func() {
		f()
		close(done)
	}()
	select {
	case <-done:
	case <-time.After(d):
		t.Fatalf("%s did not return within %v", what, d)
	}
}

// eventually fails the test when cond does not hold within a second.
func eventually(t *testing.T, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("%s: not within a second", what)
		}
		time.Sleep(time.Millisecond)
	}
}

// settle waits several wake checks long.
func settle() { time.Sleep(10 * wakeCheckDelay) }

// stop, wake, status and wait return at once while a start is creating the
// node; the calls take effect in their order: the start's node is
// discarded, and a start after the stop creates a node of its own.
func TestCallsDoNotWaitForStart(t *testing.T) {
	m, fs := newTestManager(t)
	hold, release := newHold(t)
	fs.setHold(hold)
	started := make(chan error, 1)
	go func() { started <- m.start("/Users/example/tailnet", "machine-a", "") }()
	eventually(t, "open begun", func() bool { return fs.begunCount() == 1 })

	within(t, time.Second, "wake", m.wakeNode)
	within(t, time.Second, "status", func() { statusJSON(m.hub.get()) })
	within(t, time.Second, "wait", func() { m.hub.wait(m.hub.get().Seq, 10*time.Millisecond) })
	within(t, time.Second, "stop", m.stop)
	if s := m.hub.get(); s.State != stateOff {
		t.Fatalf("after stop: %+v", s)
	}
	if _, err := m.dial("100.64.0.1:7443", time.Second); !errors.Is(err, errNotRunning) {
		t.Fatalf("dial after stop: %v", err)
	}

	// A start after the stop waits for the first creation to end.
	fs.setHold(nil)
	restarted := make(chan error, 1)
	go func() { restarted <- m.start("/Users/example/tailnet", "machine-a", "") }()
	time.Sleep(20 * time.Millisecond)
	if fs.begunCount() != 1 {
		t.Fatal("a second node was opened while the first was still being created")
	}
	release()
	if err := <-started; err != nil {
		t.Fatal(err)
	}
	if err := <-restarted; err != nil {
		t.Fatal(err)
	}
	second := replaced(t, m, fs, 2)
	eventually(t, "the stopped start's node closed", fs.node(0).isClosed)
	if second.isClosed() {
		t.Fatal("the node of the start after the stop is closed")
	}
	if s := m.hub.get(); s.State != stateStarting {
		t.Fatalf("after the second start: %+v", s)
	}
}

// A wake on a running node that recovers changes nothing.
func TestWakeRecovered(t *testing.T) {
	m, fs := newTestManager(t)
	n := startRunning(t, m, fs)
	m.wakeNode()
	settle()
	if fs.begunCount() != 1 || n.isClosed() {
		t.Fatal("a recovered node was replaced")
	}
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.rebinds != 1 {
		t.Fatalf("%d rebinds, want 1", n.rebinds)
	}
}

// A node that was running and has not recovered after a wake is replaced
// by one on the same configuration.
func TestWakeReplacesStuckNode(t *testing.T) {
	m, fs := newTestManager(t)
	n := startRunning(t, m, fs)
	m.wakeNode()
	n.set(stateStarting) // e.g. its LocalAPI does not answer
	repl := replaced(t, m, fs, 2)
	eventually(t, "old node closed", n.isClosed)
	if repl.cfg != n.cfg {
		t.Fatalf("replacement's configuration %+v, want %+v", repl.cfg, n.cfg)
	}
}

// A node that waits for the user after a wake is left alone.
func TestWakeLeavesUserWait(t *testing.T) {
	for _, st := range []string{stateNeedsLogin, stateNeedsApproval} {
		m, fs := newTestManager(t)
		n := startRunning(t, m, fs)
		m.wakeNode()
		n.set(st)
		settle()
		if fs.begunCount() != 1 {
			t.Fatalf("a node in %s was replaced", st)
		}
	}
}

// A node that was not running when the wakes arrived (offline: no control
// server) is never replaced, however many wakes come.
func TestWakeNeverReplacesNodeThatWasNotRunning(t *testing.T) {
	m, fs := newTestManager(t)
	if err := m.start("/Users/example/tailnet", "machine-a", ""); err != nil {
		t.Fatal(err)
	}
	for range 5 {
		m.wakeNode()
		time.Sleep(wakeCheckDelay / 2)
	}
	settle()
	if fs.begunCount() != 1 {
		t.Fatalf("%d nodes opened, want 1", fs.begunCount())
	}
}

// Wakes while a replacement is being created start no other.
func TestOneReplacementAtATime(t *testing.T) {
	m, fs := newTestManager(t)
	n := startRunning(t, m, fs)
	hold, release := newHold(t)
	fs.setHold(hold)
	m.wakeNode()
	n.set(stateStarting)
	eventually(t, "replacement begun", func() bool { return fs.begunCount() == 2 })
	for range 5 {
		within(t, time.Second, "wake during a replacement", m.wakeNode)
	}
	if s := m.hub.get(); s.State != stateStarting {
		t.Fatalf("during the replacement: %+v", s)
	}
	fs.setHold(nil)
	release()
	replaced(t, m, fs, 2)
	settle()
	if fs.begunCount() != 2 {
		t.Fatalf("%d nodes opened, want 2", fs.begunCount())
	}
}

// While a replaced server is still closing, no further replacement starts;
// once it has closed, a node that has still not recovered is replaced.
func TestReplacementWaitsForClose(t *testing.T) {
	m, fs := newTestManager(t)
	closeHold := make(chan struct{})
	fs.closeHold = closeHold
	n0 := startRunning(t, m, fs)
	m.wakeNode()
	n0.set(stateStarting)
	n1 := replaced(t, m, fs, 2)

	n1.set(stateRunning)
	m.publish(n1, status{State: stateRunning})
	m.wakeNode()
	n1.set(stateStarting)
	settle()
	if fs.begunCount() != 2 {
		t.Fatal("replaced while the old server was still closing")
	}
	close(closeHold)
	replaced(t, m, fs, 3)
}

// When the replacement cannot be created, the status says so, and the next
// wake creates a node again.
func TestFailedReplacementRetriesOnWake(t *testing.T) {
	m, fs := newTestManager(t)
	n := startRunning(t, m, fs)
	fs.setFail(errors.New("no space left on device"))
	m.wakeNode()
	n.set(stateStarting)
	eventually(t, "failure published", func() bool { return m.hub.get().Error != "" })
	if s := m.hub.get(); s.State != stateOff || s.Error != "no space left on device" {
		t.Fatalf("after a failed replacement: %+v", s)
	}
	if m.current() != nil {
		t.Fatal("a node without a server is in use")
	}

	fs.setFail(nil)
	m.wakeNode()
	repl := replaced(t, m, fs, 2)
	if s := m.hub.get(); s.State != stateStarting || s.Error != "" {
		t.Fatalf("after the wake: %+v", s)
	}
	if repl.cfg != n.cfg {
		t.Fatalf("new node's configuration %+v, want %+v", repl.cfg, n.cfg)
	}
}

// A failed start keeps the configuration too: a wake tries again.
func TestFailedStartRetriesOnWake(t *testing.T) {
	m, fs := newTestManager(t)
	fs.setFail(errors.New("permission denied"))
	if err := m.start("/Users/example/tailnet", "machine-a", ""); err == nil {
		t.Fatal("start did not fail")
	}
	if s := m.hub.get(); s.State != stateOff || s.Error != "permission denied" {
		t.Fatalf("after a failed start: %+v", s)
	}
	fs.setFail(nil)
	m.wakeNode()
	replaced(t, m, fs, 1)
}

// A stop during a replacement discards the replacement; no wake brings a
// node back.
func TestStopDuringReplacement(t *testing.T) {
	m, fs := newTestManager(t)
	n := startRunning(t, m, fs)
	hold, release := newHold(t)
	fs.setHold(hold)
	m.wakeNode()
	n.set(stateStarting)
	eventually(t, "replacement begun", func() bool { return fs.begunCount() == 2 })
	within(t, time.Second, "stop during a replacement", m.stop)
	release()
	eventually(t, "replacement opened", func() bool { return fs.count() == 2 })
	eventually(t, "discarded replacement closed", fs.node(1).isClosed)
	m.wakeNode()
	settle()
	if m.current() != nil || fs.begunCount() != 2 || m.hub.get().State != stateOff {
		t.Fatalf("after stop: node %v, %d opened, %+v", m.current(), fs.begunCount(), m.hub.get())
	}
}

// Before any start, and after a stop, a wake does nothing.
func TestWakeWhileOff(t *testing.T) {
	m, fs := newTestManager(t)
	m.wakeNode()
	startRunning(t, m, fs)
	m.stop()
	m.wakeNode()
	settle()
	if fs.begunCount() != 1 || m.current() != nil {
		t.Fatal("a wake while off created a node")
	}
}
