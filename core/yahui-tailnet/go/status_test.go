package main

import (
	"encoding/json"
	"net/netip"
	"testing"
	"time"

	"tailscale.com/ipn/ipnstate"
)

func TestStateOf(t *testing.T) {
	for _, tc := range []struct {
		backend  string
		haveAddr bool
		want     string
	}{
		{"", false, stateStarting},
		{"NoState", false, stateStarting},
		{"Starting", true, stateStarting},
		{"Stopped", false, stateStarting},
		{"NeedsLogin", false, stateNeedsLogin},
		{"NeedsLogin", true, stateNeedsLogin},
		{"NeedsMachineAuth", true, stateNeedsApproval},
		{"Running", false, stateStarting},
		{"Running", true, stateRunning},
		{"InUseOtherUser", false, stateStarting},
	} {
		if got := stateOf(tc.backend, tc.haveAddr); got != tc.want {
			t.Errorf("stateOf(%q, %v) = %q, want %q", tc.backend, tc.haveAddr, got, tc.want)
		}
	}
}

func TestStatusOf(t *testing.T) {
	expiry := time.Date(2027, 6, 1, 0, 0, 0, 0, time.FixedZone("", 3600))
	signedIn := func(backend string) *ipnstate.Status {
		return &ipnstate.Status{
			BackendState:   backend,
			AuthURL:        "https://login.example.com/a/1",
			TailscaleIPs:   []netip.Addr{netip.MustParseAddr("100.64.0.7"), netip.MustParseAddr("fd7a:115c:a1e0::7")},
			MagicDNSSuffix: "fallback.example.ts.net",
			CurrentTailnet: &ipnstate.TailnetStatus{Name: "example.com", MagicDNSSuffix: "example.ts.net"},
			Self:           &ipnstate.PeerStatus{DNSName: "yahui-phone.example.ts.net.", KeyExpiry: &expiry},
		}
	}

	got := statusOf(signedIn("Running"))
	want := status{
		State:     stateRunning,
		Tailnet:   "example.ts.net",
		Name:      "yahui-phone.example.ts.net",
		Addresses: []string{"100.64.0.7", "fd7a:115c:a1e0::7"},
		KeyExpiry: "2027-05-31T23:00:00Z",
	}
	if !equalStatus(got, want) {
		t.Errorf("running:\n got %+v\nwant %+v", got, want)
	}

	got = statusOf(signedIn("NeedsMachineAuth"))
	want.State = stateNeedsApproval
	if !equalStatus(got, want) {
		t.Errorf("needs_approval:\n got %+v\nwant %+v", got, want)
	}

	// The URL only in needs_login, and nothing of a former sign-in.
	got = statusOf(signedIn("NeedsLogin"))
	want = status{State: stateNeedsLogin, AuthURL: "https://login.example.com/a/1", Addresses: []string{}}
	if !equalStatus(got, want) {
		t.Errorf("needs_login:\n got %+v\nwant %+v", got, want)
	}

	// No key expiry (disabled by the admin) and no current tailnet.
	st := signedIn("Running")
	st.Self.KeyExpiry = nil
	st.CurrentTailnet = nil
	got = statusOf(st)
	if got.KeyExpiry != "" || got.Tailnet != "fallback.example.ts.net" {
		t.Errorf("key_expiry %q tailnet %q", got.KeyExpiry, got.Tailnet)
	}

	got = statusOf(&ipnstate.Status{BackendState: "Starting"})
	if got.State != stateStarting || got.Addresses == nil {
		t.Errorf("starting: %+v", got)
	}
}

func equalStatus(a, b status) bool {
	ja, _ := json.Marshal(a)
	jb, _ := json.Marshal(b)
	return string(ja) == string(jb)
}

func TestStatusJSON(t *testing.T) {
	h := newStatusHub()
	b, err := json.Marshal(h.get())
	if err != nil {
		t.Fatal(err)
	}
	want := `{"seq":1,"state":"off","auth_url":"","tailnet":"","name":"","addresses":[],"key_expiry":"","error":""}`
	if string(b) != want {
		t.Errorf("got  %s\nwant %s", b, want)
	}
}

// yt_status's answer, and its fallback, carry the sequence number: a caller
// that waits for the next one would otherwise spin.
func TestStatusJSONSeq(t *testing.T) {
	s := status{Seq: 42, State: stateRunning, Addresses: []string{"100.64.0.7"}}
	for _, j := range []string{statusJSON(s), fallbackJSON(s)} {
		var got status
		if err := json.Unmarshal([]byte(j), &got); err != nil {
			t.Fatalf("%s: %v", j, err)
		}
		if got.Seq != 42 || got.State != stateRunning {
			t.Errorf("%s: seq %d state %q", j, got.Seq, got.State)
		}
	}
}

func TestStatusHubSeq(t *testing.T) {
	h := newStatusHub()
	if got := h.wait(0, time.Hour); got != 1 {
		t.Fatalf("first wait = %d, want 1 at once", got)
	}
	h.set(status{State: stateOff}) // same as the initial status
	if got := h.get().Seq; got != 1 {
		t.Fatalf("unchanged status moved seq to %d", got)
	}
	h.set(status{State: stateStarting})
	if got := h.get().Seq; got != 2 {
		t.Fatalf("seq = %d, want 2", got)
	}
	h.set(status{State: stateStarting, Addresses: []string{}})
	if got := h.get().Seq; got != 2 {
		t.Fatalf("nil and empty addresses differ: seq %d", got)
	}
	h.set(status{State: stateStarting, Error: "x"})
	if got := h.get().Seq; got != 3 {
		t.Fatalf("error change: seq %d, want 3", got)
	}

	start := time.Now()
	if got := h.wait(3, 30*time.Millisecond); got != 3 {
		t.Fatalf("timed out wait = %d", got)
	}
	if time.Since(start) < 25*time.Millisecond {
		t.Fatal("wait returned before its time")
	}
	if got := h.wait(3, 0); got != 3 {
		t.Fatalf("zero timeout = %d", got)
	}

	done := make(chan int64)
	go func() { done <- h.wait(3, time.Minute) }()
	time.Sleep(20 * time.Millisecond)
	h.set(status{State: stateRunning, Addresses: []string{"100.64.0.7"}})
	select {
	case got := <-done:
		if got != 4 {
			t.Fatalf("woken wait = %d, want 4", got)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("wait not woken by a change")
	}
}
