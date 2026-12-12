//go:build !ts_omit_logtail || !ts_omit_portmapper

package main

// This package creates a Tailscale node and builds only with the tags in
// build-tags.txt: without ts_omit_logtail the node would upload its logs,
// without ts_omit_portmapper it would send UPnP, NAT-PMP and PCP requests.
// The undefined name stops any build without them.
var _ = ts_omit_logtail_and_ts_omit_portmapper_are_required_see_build_tags_txt
