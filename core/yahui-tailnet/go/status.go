package main

import (
	"encoding/json"
	"fmt"
	"reflect"
	"strings"
	"sync"
	"time"

	"tailscale.com/ipn/ipnstate"
)

// The node's states (docs/02-gateway/02.09-device-tailnet.md).
const (
	stateOff           = "off"
	stateStarting      = "starting"
	stateNeedsLogin    = "needs_login"
	stateNeedsApproval = "needs_approval"
	stateRunning       = "running"
)

// status is the JSON that yt_status returns.
type status struct {
	Seq       int64    `json:"seq"`
	State     string   `json:"state"`
	AuthURL   string   `json:"auth_url"`
	Tailnet   string   `json:"tailnet"`
	Name      string   `json:"name"`
	Addresses []string `json:"addresses"`
	KeyExpiry string   `json:"key_expiry"`
	Error     string   `json:"error"`
}

// statusJSON is s as yt_status returns it. Encoding these fields cannot
// fail; should it, the answer still carries seq, so that a caller waiting
// for the next seq does not spin.
func statusJSON(s status) string {
	b, err := json.Marshal(s)
	if err != nil {
		return fallbackJSON(s)
	}
	return string(b)
}

func fallbackJSON(s status) string {
	return fmt.Sprintf(`{"seq":%d,"state":%q,"auth_url":"","tailnet":"","name":"","addresses":[],"key_expiry":"","error":"status not encodable"}`,
		s.Seq, s.State)
}

// stateOf maps the backend's state to the node's state. A node is running
// only once it also has an address; every state that is neither a wait for
// the user nor running (no state yet, starting, stopped on the way back
// from a sign-out) counts as starting.
func stateOf(backend string, haveAddr bool) string {
	switch backend {
	case "NeedsLogin":
		return stateNeedsLogin
	case "NeedsMachineAuth":
		return stateNeedsApproval
	case "Running":
		if haveAddr {
			return stateRunning
		}
	}
	return stateStarting
}

// statusOf builds the status from the node's own status (peers are not
// needed). Seq and Error are left to the caller. The sign-in URL is only
// carried in needs_login; the tailnet, the node's name, addresses and key
// expiry only once signed in (needs_approval and running).
func statusOf(st *ipnstate.Status) status {
	s := status{State: stateOf(st.BackendState, len(st.TailscaleIPs) > 0), Addresses: []string{}}
	switch s.State {
	case stateNeedsLogin:
		s.AuthURL = st.AuthURL
	case stateNeedsApproval, stateRunning:
		if st.CurrentTailnet != nil {
			s.Tailnet = st.CurrentTailnet.MagicDNSSuffix
		}
		if s.Tailnet == "" {
			s.Tailnet = st.MagicDNSSuffix
		}
		for _, a := range st.TailscaleIPs {
			s.Addresses = append(s.Addresses, a.String())
		}
		if self := st.Self; self != nil {
			s.Name = strings.TrimSuffix(self.DNSName, ".")
			if self.KeyExpiry != nil && !self.KeyExpiry.IsZero() {
				s.KeyExpiry = self.KeyExpiry.UTC().Format(time.RFC3339)
			}
		}
	}
	return s
}

// statusHub holds the published status. Its sequence number advances
// whenever a field other than seq changes; wait blocks on it.
type statusHub struct {
	mu      sync.Mutex
	cur     status
	changed chan struct{} // closed and replaced on every change
}

func newStatusHub() *statusHub {
	// seq starts at 1 so that a first wait with seen 0 returns at once.
	return &statusHub{
		cur:     status{Seq: 1, State: stateOff, Addresses: []string{}},
		changed: make(chan struct{}),
	}
}

func (h *statusHub) set(s status) {
	if s.Addresses == nil {
		s.Addresses = []string{}
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	s.Seq = h.cur.Seq
	if reflect.DeepEqual(s, h.cur) {
		return
	}
	s.Seq++
	h.cur = s
	close(h.changed)
	h.changed = make(chan struct{})
}

func (h *statusHub) get() status {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.cur
}

// wait returns the sequence number as soon as it differs from seen, or when
// d has passed.
func (h *statusHub) wait(seen int64, d time.Duration) int64 {
	h.mu.Lock()
	seq, ch := h.cur.Seq, h.changed
	h.mu.Unlock()
	if seq != seen || d <= 0 {
		return seq
	}
	t := time.NewTimer(d)
	defer t.Stop()
	select {
	case <-ch:
	case <-t.C:
	}
	return h.get().Seq
}
