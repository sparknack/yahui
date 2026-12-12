package main

import (
	"io"
	"net"
	"os"
	"runtime"
	"syscall"
	"testing"
	"time"
)

// unixPair returns both ends of an in-memory stream that, like a TCP
// connection, can be half-closed.
func unixPair(t *testing.T) (*net.UnixConn, *net.UnixConn) {
	t.Helper()
	fds, err := socketpair()
	if err != nil {
		t.Fatal(err)
	}
	conn := func(fd int) *net.UnixConn {
		f := os.NewFile(uintptr(fd), "pair")
		defer f.Close()
		c, err := net.FileConn(f)
		if err != nil {
			t.Fatal(err)
		}
		return c.(*net.UnixConn)
	}
	return conn(fds[0]), conn(fds[1])
}

// spliced is a splice whose remote side is an in-memory stream: hub is the
// far end of that stream (the peer), caller the caller's end of the socket
// pair.
type spliced struct {
	hub, caller *net.UnixConn
	callerFile  *os.File // owns the descriptor splice returned
	callerFD    int
	done        <-chan struct{}
}

func newSpliced(t *testing.T) *spliced {
	t.Helper()
	old := closeProbe
	closeProbe = 10 * time.Millisecond
	t.Cleanup(func() { closeProbe = old })

	near, hub := unixPair(t)
	fd, done, err := splice(near)
	if err != nil {
		t.Fatal(err)
	}
	f := os.NewFile(uintptr(fd), "caller")
	c, err := net.FileConn(f) // a duplicate; the original stays open for the flag checks
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		f.Close()
		c.Close()
		hub.Close()
	})
	return &spliced{hub: hub, caller: c.(*net.UnixConn), callerFile: f, callerFD: fd, done: done}
}

func (s *spliced) closeCallerFD(t *testing.T) {
	t.Helper()
	// Both descriptors of the caller's end, so the end is closed entirely.
	s.caller.Close()
	if err := s.callerFile.Close(); err != nil {
		t.Fatal(err)
	}
}

func write(t *testing.T, c net.Conn, s string) {
	t.Helper()
	if _, err := c.Write([]byte(s)); err != nil {
		t.Fatalf("write %q: %v", s, err)
	}
}

func readN(t *testing.T, c net.Conn, want string) {
	t.Helper()
	c.SetReadDeadline(time.Now().Add(5 * time.Second))
	buf := make([]byte, len(want))
	if _, err := io.ReadFull(c, buf); err != nil || string(buf) != want {
		t.Fatalf("read %q, %v; want %q", buf, err, want)
	}
}

func readEOF(t *testing.T, c net.Conn) {
	t.Helper()
	c.SetReadDeadline(time.Now().Add(5 * time.Second))
	buf := make([]byte, 16)
	n, err := c.Read(buf)
	if err != io.EOF {
		t.Fatalf("read %q, %v; want EOF", buf[:n], err)
	}
}

func waitDone(t *testing.T, done <-chan struct{}) {
	t.Helper()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("relay did not end")
	}
}

func TestSpliceFlags(t *testing.T) {
	near, hub := unixPair(t)
	defer hub.Close()
	fd, done, err := splice(near)
	if err != nil {
		t.Fatal(err)
	}
	flags, err := fcntl(fd, syscall.F_GETFD)
	if err != nil || flags&syscall.FD_CLOEXEC == 0 {
		t.Errorf("close-on-exec not set: %#x %v", flags, err)
	}
	if v, err := syscall.GetsockoptInt(fd, syscall.SOL_SOCKET, syscall.SO_NOSIGPIPE); err != nil || v == 0 {
		t.Errorf("SO_NOSIGPIPE not set: %d %v", v, err)
	}
	if v, err := syscall.GetsockoptInt(fd, syscall.SOL_SOCKET, syscall.SO_TYPE); err != nil || v != syscall.SOCK_STREAM {
		t.Errorf("not a stream socket: %d %v", v, err)
	}
	fl, err := fcntl(fd, syscall.F_GETFL)
	if err != nil || fl&syscall.O_NONBLOCK != 0 {
		t.Errorf("caller's end is not blocking: %#x %v", fl, err)
	}
	f := os.NewFile(uintptr(fd), "caller")
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	waitDone(t, done)
}

func fcntl(fd, cmd int) (int, error) {
	r, _, e := syscall.Syscall(syscall.SYS_FCNTL, uintptr(fd), uintptr(cmd), 0)
	if e != 0 {
		return 0, e
	}
	return int(r), nil
}

// The caller stops sending first; the peer goes on, then ends too.
func TestSpliceCallerHalfClose(t *testing.T) {
	s := newSpliced(t)
	write(t, s.caller, "hello")
	readN(t, s.hub, "hello")
	write(t, s.hub, "hi")
	readN(t, s.caller, "hi")

	if err := s.caller.CloseWrite(); err != nil {
		t.Fatal(err)
	}
	readEOF(t, s.hub)
	// Still open the other way, across many close probes.
	time.Sleep(100 * time.Millisecond)
	write(t, s.hub, "late reply")
	readN(t, s.caller, "late reply")
	if err := s.hub.CloseWrite(); err != nil {
		t.Fatal(err)
	}
	readEOF(t, s.caller)
	waitDone(t, s.done)
}

// The peer stops sending first; the caller goes on, then ends too.
func TestSplicePeerHalfClose(t *testing.T) {
	s := newSpliced(t)
	write(t, s.hub, "bye")
	if err := s.hub.CloseWrite(); err != nil {
		t.Fatal(err)
	}
	readN(t, s.caller, "bye")
	readEOF(t, s.caller)
	write(t, s.caller, "after")
	readN(t, s.hub, "after")
	select {
	case <-s.done:
		t.Fatal("relay ended while the caller was still sending")
	case <-time.After(50 * time.Millisecond):
	}
	if err := s.caller.CloseWrite(); err != nil {
		t.Fatal(err)
	}
	readEOF(t, s.hub)
	waitDone(t, s.done)
}

// The caller closes its end while the peer has nothing to say: the relay
// notices without any traffic, closes the peer stream and leaves nothing
// behind.
func TestSpliceCallerClosesEarly(t *testing.T) {
	before := runtime.NumGoroutine()
	s := newSpliced(t)
	s.closeCallerFD(t)
	readEOF(t, s.hub)
	waitDone(t, s.done)
	// The peer stream is closed, not only half-closed.
	s.hub.SetWriteDeadline(time.Now().Add(5 * time.Second))
	var err error
	for i := 0; i < 100 && err == nil; i++ {
		_, err = s.hub.Write([]byte("x"))
	}
	if err == nil {
		t.Error("peer stream still writable after the caller closed")
	}
	deadline := time.Now().Add(5 * time.Second)
	for runtime.NumGoroutine() > before && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
	}
	if n := runtime.NumGoroutine(); n > before {
		t.Errorf("%d goroutines left behind", n-before)
	}
}

// The peer drops the stream: the caller reads the end of the stream.
func TestSplicePeerCloses(t *testing.T) {
	s := newSpliced(t)
	write(t, s.hub, "last")
	s.hub.Close()
	readN(t, s.caller, "last")
	readEOF(t, s.caller)
	s.closeCallerFD(t)
	waitDone(t, s.done)
}

// A large transfer both ways at once arrives intact.
func TestSpliceBulk(t *testing.T) {
	s := newSpliced(t)
	data := make([]byte, 4<<20)
	for i := range data {
		data[i] = byte(i * 7)
	}
	errc := make(chan error, 2)
	go func() {
		_, err := s.caller.Write(data)
		if err == nil {
			err = s.caller.CloseWrite()
		}
		errc <- err
	}()
	go func() {
		_, err := s.hub.Write(data)
		if err == nil {
			err = s.hub.CloseWrite()
		}
		errc <- err
	}()
	check := func(c *net.UnixConn) {
		c.SetReadDeadline(time.Now().Add(20 * time.Second))
		got, err := io.ReadAll(c)
		if err != nil || len(got) != len(data) {
			t.Fatalf("read %d bytes, %v", len(got), err)
		}
		for i := range got {
			if got[i] != data[i] {
				t.Fatalf("byte %d differs", i)
			}
		}
	}
	check(s.hub)
	check(s.caller)
	for range 2 {
		if err := <-errc; err != nil {
			t.Fatal(err)
		}
	}
	waitDone(t, s.done)
}
