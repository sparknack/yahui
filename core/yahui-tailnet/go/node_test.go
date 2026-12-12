package main

import (
	"testing"
	"time"

	gvisorlog "gvisor.dev/gvisor/pkg/log"
)

// When the node asks for a sign-in URL by itself.
func TestSignIn(t *testing.T) {
	t0 := time.Date(2027, 1, 1, 0, 0, 0, 0, time.UTC)
	at := func(d time.Duration) time.Time { return t0.Add(d) }
	type step struct {
		backend string
		haveURL bool
		at      time.Duration
		ask     bool
	}
	for _, tc := range []struct {
		name  string
		asked bool // an ask was made at t0 (tsnet at start, yt_login)
		steps []step
	}{
		{"fresh start: tsnet has asked", true, []step{
			{"NeedsLogin", false, time.Second, false},
			{"NeedsLogin", false, 5 * time.Second, false},
			{"NeedsLogin", true, 6 * time.Second, false},
			{"NeedsLogin", true, 30 * time.Second, false},
			{"Starting", false, 40 * time.Second, false},
			{"Running", false, 41 * time.Second, false},
		}},
		{"no URL after the grace: one more ask, then none", true, []step{
			{"NeedsLogin", false, loginGrace - time.Second, false},
			{"NeedsLogin", false, loginGrace, true},
			{"NeedsLogin", false, loginGrace + time.Second, false},
			{"NeedsLogin", false, 3 * loginGrace, false},
			{"NeedsLogin", false, 10 * loginGrace, false},
		}},
		{"start with a stored key, then removed from the tailnet", true, []step{
			{"NoState", false, time.Second, false},
			{"NeedsLogin", false, 2 * time.Second, true},
			{"NeedsLogin", false, 3 * time.Second, false},
			{"NeedsLogin", true, 4 * time.Second, false},
		}},
		{"key expiry while running, twice", false, []step{
			{"Running", false, time.Second, false},
			{"NeedsLogin", false, time.Hour, true},
			{"NeedsLogin", false, time.Hour + time.Second, false},
			{"NeedsLogin", true, time.Hour + 2*time.Second, false},
			{"Starting", false, time.Hour + time.Minute, false},
			{"Running", false, time.Hour + time.Minute, false},
			{"NeedsLogin", false, 2 * time.Hour, true},
		}},
		{"a URL already there", false, []step{
			{"NeedsLogin", true, time.Second, false},
			{"NeedsLogin", true, time.Hour, false},
		}},
	} {
		var l signIn
		if tc.asked {
			l.asked = t0
		}
		for i, s := range tc.steps {
			if got := l.observe(s.backend, s.haveURL, at(s.at)); got != s.ask {
				t.Errorf("%s, step %d (%s, url %v, +%v): ask %v, want %v", tc.name, i, s.backend, s.haveURL, s.at, got, s.ask)
			}
		}
	}

	// During a sign-out the backend has a blank profile: no ask at all.
	l := signIn{paused: true}
	if l.observe("NeedsLogin", false, t0) || l.observe("NeedsLogin", false, at(time.Hour)) {
		t.Error("asked during a sign-out")
	}
	// After it (the state is reset), the node asks at once.
	l = signIn{}
	if !l.observe("NeedsLogin", false, at(time.Hour)) {
		t.Error("no ask after a sign-out")
	}
}

// gVisor's logger writes to stderr unless told otherwise.
func TestGvisorLogDiscarded(t *testing.T) {
	if _, ok := gvisorlog.Log().Emitter.(noLog); !ok {
		t.Errorf("gVisor logs to %T", gvisorlog.Log().Emitter)
	}
}
