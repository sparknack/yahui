// Command yahui-tailnet is the device's own Tailscale node (tsnet), built
// with -buildmode=c-archive as libyahui_tailnet.a. Its C interface is
// core/yahui-tailnet/include/yahui_tailnet.h; the design is
// docs/02-gateway/02.09-device-tailnet.md.
package main

/*
#include <stdint.h>
#include <stdlib.h>
*/
import "C"

import (
	"errors"
	"io"
	"log"
	"time"
	"unsafe"

	gvisorlog "gvisor.dev/gvisor/pkg/log"
)

func init() {
	// Nothing of the library reaches stderr. tsnet's own loggers are set
	// per server; these catch packages that use the log package directly,
	// and gVisor's logger, which writes to stderr by default.
	log.SetOutput(io.Discard)
	gvisorlog.SetTarget(noLog{})
}

// noLog is a gVisor log target that drops everything.
type noLog struct{}

func (noLog) Emit(int, gvisorlog.Level, time.Time, string, ...any) {}

func main() {}

func cerr(err error) *C.char {
	if err == nil {
		return nil
	}
	return C.CString(err.Error())
}

//export yt_start
func yt_start(dir, hostname, controlURL *C.char) *C.char {
	return cerr(mgr.start(C.GoString(dir), C.GoString(hostname), C.GoString(controlURL)))
}

//export yt_stop
func yt_stop() {
	mgr.stop()
}

//export yt_status
func yt_status() *C.char {
	return C.CString(statusJSON(mgr.hub.get()))
}

//export yt_wait
func yt_wait(seen C.int64_t, timeoutMs C.int32_t) C.int64_t {
	return C.int64_t(mgr.hub.wait(int64(seen), time.Duration(timeoutMs)*time.Millisecond))
}

//export yt_login
func yt_login() *C.char {
	return cerr(mgr.login())
}

//export yt_logout
func yt_logout() *C.char {
	return cerr(mgr.logout())
}

//export yt_dial
func yt_dial(addr *C.char, timeoutMs C.int32_t, fd *C.int) *C.char {
	if fd == nil {
		return cerr(errors.New("fd is NULL"))
	}
	*fd = -1
	s, err := mgr.dial(C.GoString(addr), time.Duration(timeoutMs)*time.Millisecond)
	if err != nil {
		return cerr(err)
	}
	*fd = C.int(s)
	return nil
}

//export yt_wake
func yt_wake() {
	mgr.wakeNode()
}

//export yt_free
func yt_free(p *C.char) {
	C.free(unsafe.Pointer(p))
}
