// Command yahui-testnet runs a tailnet on loopback for tests and is never
// part of the app: Tailscale's test control server with a local DERP relay
// and STUN server, and a helper node that forwards every TCP connection to
// its tailnet port to a local address.
//
//	yahui-testnet --dir DIR --forward HOST:PORT [--port 7443] [--login]
//
// When ready it prints one line of JSON on stdout:
//
//	{"control_url":"http://127.0.0.1:N","address":"100.64.0.1:7443","name":"machine-a.example.ts.net:7443"}
//
// (name is empty when the control server gives the helper none). With
// --login every other node must sign in; an HTTP GET of the sign-in URL it
// is given completes the sign-in. Logs go to stderr. It runs until stdin
// reaches end of file or it gets SIGTERM or SIGINT. It builds only with the
// tags in build-tags.txt (apple/scripts/build-tailnet.sh --testnet).
package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"log"
	"os"
	"os/signal"
	"syscall"

	"yahui-tailnet/internal/testnet"
)

func main() {
	dir := flag.String("dir", "", "directory for the helper node's state (required)")
	forward := flag.String("forward", "", "HOST:PORT that connections to the helper are forwarded to (required)")
	port := flag.Uint("port", 7443, "the helper's tailnet port")
	login := flag.Bool("login", false, "nodes other than the helper must sign in")
	flag.Parse()
	if *dir == "" || *forward == "" || *port == 0 || *port > 65535 || flag.NArg() != 0 {
		fmt.Fprintln(os.Stderr, "usage: yahui-testnet --dir DIR --forward HOST:PORT [--port 7443] [--login]")
		os.Exit(2)
	}
	logger := log.New(os.Stderr, "yahui-testnet: ", log.LstdFlags)
	log.SetOutput(os.Stderr)

	tn, err := testnet.Start(context.Background(), testnet.Config{
		Dir:     *dir,
		Forward: *forward,
		Port:    uint16(*port),
		Login:   *login,
		Logf:    logger.Printf,
	})
	if err != nil {
		logger.Printf("start: %v", err)
		os.Exit(1)
	}
	line, _ := json.Marshal(struct {
		ControlURL string `json:"control_url"`
		Address    string `json:"address"`
		Name       string `json:"name"`
	}{tn.ControlURL, tn.Address, tn.Name})
	os.Stdout.Write(append(line, '\n'))

	done := make(chan string, 2)
	go func() {
		io.Copy(io.Discard, os.Stdin)
		done <- "stdin closed"
	}()
	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGTERM, syscall.SIGINT)
	go func() { done <- (<-sig).String() }()
	logger.Printf("stopping: %s", <-done)
	tn.Close()
}
