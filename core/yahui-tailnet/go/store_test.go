package main

import (
	"errors"
	"path/filepath"
	"testing"

	"tailscale.com/ipn"
	"tailscale.com/ipn/store"
	"tailscale.com/types/logger"
)

// A retired node's store no longer writes the state file that its
// replacement has opened.
func TestGatedStore(t *testing.T) {
	path := filepath.Join(t.TempDir(), stateFileName)
	open := func() ipn.StateStore {
		s, err := store.New(logger.Discard, path)
		if err != nil {
			t.Fatal(err)
		}
		return s
	}
	old := &gatedStore{inner: open()}
	if err := old.WriteState("k", []byte("old")); err != nil {
		t.Fatal(err)
	}
	old.retire()

	repl := &gatedStore{inner: open()}
	if b, err := repl.ReadState("k"); err != nil || string(b) != "old" {
		t.Fatalf("replacement reads %q, %v", b, err)
	}
	if err := repl.WriteState("k", []byte("new")); err != nil {
		t.Fatal(err)
	}
	if err := old.WriteState("k", []byte("stale")); !errors.Is(err, errRetired) {
		t.Fatalf("retired write: %v", err)
	}
	if b, err := open().ReadState("k"); err != nil || string(b) != "new" {
		t.Fatalf("file holds %q, %v", b, err)
	}
	if b, err := old.ReadState("k"); err != nil || string(b) != "old" {
		t.Fatalf("retired store reads %q, %v", b, err)
	}
}
