package main

import (
	"errors"
	"sync"

	"tailscale.com/ipn"
)

var errRetired = errors.New("state store retired: a newer node owns the state directory")

// gatedStore wraps a node's state store so that a node that has been
// stopped or replaced stops writing. Its replacement opens the same state
// file while the old node may still be closing; from then on only the new
// node writes it.
type gatedStore struct {
	inner ipn.StateStore

	mu      sync.Mutex // held across a write, so retire waits for one in flight
	retired bool
}

func (s *gatedStore) ReadState(id ipn.StateKey) ([]byte, error) {
	return s.inner.ReadState(id)
}

func (s *gatedStore) WriteState(id ipn.StateKey, bs []byte) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.retired {
		return errRetired
	}
	return s.inner.WriteState(id, bs)
}

// retire refuses every later write; it returns once no write is in flight.
func (s *gatedStore) retire() {
	s.mu.Lock()
	s.retired = true
	s.mu.Unlock()
}
