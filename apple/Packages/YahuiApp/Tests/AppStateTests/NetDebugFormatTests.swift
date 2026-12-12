import Foundation
import Testing
@testable import AppState

@Suite struct NetDebugFormatTests {
    @Test func latencyToneBoundaries() {
        #expect(NetLatencyTone.of(ms: 0) == .good)
        #expect(NetLatencyTone.of(ms: 49) == .good)
        #expect(NetLatencyTone.of(ms: 49.4) == .good)
        #expect(NetLatencyTone.of(ms: 50) == .fair)
        #expect(NetLatencyTone.of(ms: 100) == .fair)
        #expect(NetLatencyTone.of(ms: 199) == .fair)
        #expect(NetLatencyTone.of(ms: 200) == .poor)
        #expect(NetLatencyTone.of(ms: 1500) == .poor)
        #expect(NetLatencyTone.of(ms: nil) == .none)
        #expect(NetLatencyTone.of(ms: .nan) == .none)
        #expect(NetLatencyTone.of(ms: -1) == .none)
    }

    @Test func latencyCellsSayDashOrTimeout() {
        let now = Date(timeIntervalSince1970: 1000)
        #expect(NetLatencyCell.make(ms: 42, at: now, now: now) == NetLatencyCell(text: "42 ms", tone: .good))
        #expect(NetLatencyCell.make(ms: 199, at: now.addingTimeInterval(-5), now: now) == NetLatencyCell(text: "199 ms", tone: .fair))
        #expect(NetLatencyCell.make(ms: 200, now: now) == NetLatencyCell(text: "200 ms", tone: .poor))
        #expect(NetLatencyCell.make(ms: nil, now: now) == NetLatencyCell(text: "—", tone: .none))
        #expect(NetLatencyCell.make(ms: 30, at: now.addingTimeInterval(-21), now: now) == NetLatencyCell(text: "timeout", tone: .none))
    }

    @Test func addressesAreHostAndPortOnly() {
        #expect(NetDebugFormat.hostPort("wss://relay.example.com/v1/connect?token=secret") == "relay.example.com:443")
        #expect(NetDebugFormat.hostPort("wss://relay.example.com:8443/path?x=1#frag") == "relay.example.com:8443")
        #expect(NetDebugFormat.hostPort("wss://user:pass@relay.example.com/x") == "relay.example.com:443")
        #expect(NetDebugFormat.hostPort("ws://relay.example.com") == "relay.example.com:80")
        #expect(NetDebugFormat.hostPort("https://relay.example.com?x") == "relay.example.com:443")
        #expect(NetDebugFormat.hostPort("relay.example.com") == "relay.example.com")
        #expect(NetDebugFormat.hostPort("100.100.1.1:7443") == "100.100.1.1:7443")
        #expect(NetDebugFormat.hostPort("[fd7a:115c:a1e0::1]:7443") == "[fd7a:115c:a1e0::1]:7443")
        #expect(NetDebugFormat.hostPort("wss://[2001:db8::1]/relay?token=t") == "[2001:db8::1]:443")
        #expect(NetDebugFormat.hostPort("fe80::1") == "[fe80::1]")
        #expect(NetDebugFormat.hostPort("unix:/Users/someone/.yahui/hub.sock") == "local socket")
        #expect(NetDebugFormat.hostPort("  ") == nil)
        #expect(NetDebugFormat.hostPort(nil) == nil)
        for s in ["wss://relay.example.com/a?token=secret", "wss://u:secret@relay.example.com"] {
            #expect(!(NetDebugFormat.hostPort(s) ?? "").contains("secret"))
        }
    }

    @Test func linkKinds() {
        #expect(NetDebugFormat.linkKind(route: "relay", address: "wss://relay.example.com/x") == "Relay")
        #expect(NetDebugFormat.linkKind(route: "local_socket", address: nil) == "Local socket")
        #expect(NetDebugFormat.linkKind(route: "tls", address: "100.100.1.1:7443") == "Tailscale")
        #expect(NetDebugFormat.linkKind(route: "tls", address: nil) == "TLS")
        // The device's own node, apart from the system's Tailscale at the same address.
        #expect(NetDebugFormat.linkKind(route: "tailnet", address: "100.100.1.1:7443") == "Tailscale (Yahui)")
        #expect(NetDebugFormat.linkKind(route: "tailnet", address: nil) == "Tailscale (Yahui)")
        #expect(NetDebugFormat.linkKind(route: nil, address: nil) == "—")
    }

    @Test func recentEventsNewestFirstAndCapped() {
        let t0 = Date(timeIntervalSince1970: 1000)
        let changes = (0..<15).map { i in
            NetRouteChange(machine: "m\(i)", from: "LAN · direct", to: "Relay · via Mac", at: t0.addingTimeInterval(Double(i)),
                           unreachableMs: nil, msBefore: nil, msAfter: nil)
        }
        let r = NetDebugFormat.recentEvents(changes.shuffled(), limit: 10)
        #expect(r.count == 10)
        #expect(r.first?.machine == "m14" && r.last?.machine == "m5")
        let c = NetRouteChange(machine: "Studio", from: "Tailscale · direct", to: "Relay · via Mac", at: t0,
                               unreachableMs: 2400, msBefore: 30, msAfter: 80)
        #expect(NetDebugFormat.eventText(c) == "Studio: Tailscale · direct → Relay · via Mac, unreachable 2.4 s · 30 ms before, 80 ms after")
    }
}
