package main

import (
	"errors"
	"io"
	"net"
	"os"
	"sync"
	"syscall"
	"time"
)

// halfConn is a stream that can end its sending half on its own.
type halfConn interface {
	net.Conn
	CloseWrite() error
}

// Buffer size of both ends of the socket pair (the default of 8 KiB costs a
// wakeup per 8 KiB).
const pairBuffer = 256 << 10

// How often a stream whose caller has stopped sending checks whether the
// caller has closed its end entirely.
var closeProbe = time.Second

// splice connects c to a new socket pair and returns the caller's end, a
// blocking stream socket with close-on-exec and SO_NOSIGPIPE set. Bytes are
// copied both ways; an end of stream on one side becomes an end of stream
// (shutdown of the sending half) on the other; any error, or both
// directions having ended, closes everything. done is closed once both
// copies have returned and both of Go's ends are closed. c is closed on
// failure.
func splice(c halfConn) (fd int, done <-chan struct{}, err error) {
	fds, err := socketpair()
	if err != nil {
		c.Close()
		return -1, nil, err
	}
	for _, s := range fds {
		syscall.SetsockoptInt(s, syscall.SOL_SOCKET, syscall.SO_NOSIGPIPE, 1)
		syscall.SetsockoptInt(s, syscall.SOL_SOCKET, syscall.SO_SNDBUF, pairBuffer)
		syscall.SetsockoptInt(s, syscall.SOL_SOCKET, syscall.SO_RCVBUF, pairBuffer)
	}
	f := os.NewFile(uintptr(fds[1]), "yahui-tailnet")
	fc, err := net.FileConn(f) // a duplicate of fds[1], in Go's poller
	f.Close()
	if err != nil {
		syscall.Close(fds[0])
		c.Close()
		return -1, nil, err
	}
	local, ok := fc.(*net.UnixConn)
	if !ok {
		fc.Close()
		syscall.Close(fds[0])
		c.Close()
		return -1, nil, errors.New("socket pair is not a unix socket")
	}
	ch := make(chan struct{})
	// Read here, not in the relay, so a test can change it without a race.
	go relay(c, local, ch, closeProbe)
	return fds[0], ch, nil
}

// socketpair returns a connected AF_UNIX stream pair, both ends
// close-on-exec.
func socketpair() ([2]int, error) {
	syscall.ForkLock.RLock()
	defer syscall.ForkLock.RUnlock()
	fds, err := syscall.Socketpair(syscall.AF_UNIX, syscall.SOCK_STREAM, 0)
	if err != nil {
		return fds, os.NewSyscallError("socketpair", err)
	}
	syscall.CloseOnExec(fds[0])
	syscall.CloseOnExec(fds[1])
	return fds, nil
}

// relay copies between the remote stream and Go's end of the socket pair
// until both directions have ended or one has failed, then closes both.
func relay(remote halfConn, local *net.UnixConn, done chan<- struct{}, probe time.Duration) {
	var once sync.Once
	closeAll := func() {
		once.Do(func() {
			remote.Close()
			local.Close()
		})
	}
	stop := make(chan struct{})
	var wg sync.WaitGroup
	wg.Add(2)
	go func() { // remote -> caller
		defer wg.Done()
		if _, err := io.Copy(local, remote); err != nil || local.CloseWrite() != nil {
			closeAll()
		}
	}()
	go func() { // caller -> remote
		defer wg.Done()
		if _, err := io.Copy(remote, local); err != nil || remote.CloseWrite() != nil {
			closeAll()
			return
		}
		// The caller has stopped sending: it shut down its sending half or
		// closed its end. Only a write can tell the two apart, and the
		// other direction may have nothing to write, so probe until the
		// stream ends.
		go func() {
			if waitClosed(local, stop, probe) {
				closeAll()
			}
		}()
	}()
	wg.Wait()
	closeAll()
	close(stop)
	close(done)
}

// waitClosed reports true once the other end of c is closed entirely
// (checked every probe), false when stop is closed first. A write of zero bytes fails with EPIPE once the
// other end can no longer receive, and sends nothing otherwise.
func waitClosed(c *net.UnixConn, stop <-chan struct{}, probe time.Duration) bool {
	rc, err := c.SyscallConn()
	if err != nil {
		return true
	}
	t := time.NewTicker(probe)
	defer t.Stop()
	for {
		select {
		case <-stop:
			return false
		case <-t.C:
		}
		var gone bool
		if err := rc.Control(func(fd uintptr) {
			_, werr := syscall.Write(int(fd), nil)
			gone = werr == syscall.EPIPE
		}); err != nil {
			return true // closed by the relay itself
		}
		if gone {
			return true
		}
	}
}
