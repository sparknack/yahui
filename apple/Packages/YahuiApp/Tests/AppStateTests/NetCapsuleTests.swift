import Foundation
import Testing
@testable import AppState

/// A feed of prepared reports (no network).
private final class FakeStream: NetworkDebugStream, @unchecked Sendable {
    var reports: [String]
    private(set) var closed = false
    init(_ r: [String]) { reports = r }
    func next() async -> String? {
        if closed || reports.isEmpty { return nil }
        return reports.removeFirst()
    }
    func reset() async throws {}
    func close() { closed = true }
}

private final class FakeSource: NetworkDebugSource, @unchecked Sendable {
    let stream: FakeStream
    private(set) var opened = 0
    init(_ s: FakeStream) { stream = s }
    func openNetworkDebug(intervalMs: UInt32) -> any NetworkDebugStream { opened += 1; return stream }
}

private func report(down: UInt64, up: UInt64, rateDown: UInt64, rateUp: UInt64, debug: UInt64 = 0) -> String {
    """
    {"taken_at_unix_ms":1,"coverage":{"note":"","measured":[],"excluded":[]},"hubs":[{"index":0,"gateway_id":"g1","route":"tls","connected":true,
     "traffic":{"age_ms":5000,"latency":"round_trip","purposes":[
      {"purpose":"terminal_output","in":{"bytes":\(down),"messages":3},"out":{"bytes":\(up),"messages":1},
       "recent":[{"window":1,"secs":1,"in":{"bytes":\(rateDown),"messages":1},"out":{"bytes":\(rateUp),"messages":1}}],
       "requests":{"count":2,"errors":0,"avg_us":9000,"p50_us":9000,"p95_us":9000,"max_us":9000,"last_us":12000}},
      {"purpose":"debug","in":{"bytes":\(debug),"messages":1},"out":{"bytes":\(debug),"messages":1},"recent":[],"requests":null}]}}]}
    """
}

@MainActor @Suite struct NetCapsuleTests {
    @Test func addressesAreClassified() {
        #expect(NetRouteClass.kind(address: "100.101.102.103:7443") == .tailscale)
        #expect(NetRouteClass.kind(address: "100.63.0.1") == .internet)
        #expect(NetRouteClass.kind(address: "[fd7a:115c:a1e0::1]:7443") == .tailscale)
        #expect(NetRouteClass.kind(address: "mac.tail1234.ts.net") == .tailscale)
        #expect(NetRouteClass.kind(address: "192.168.1.20:7443") == .lan)
        #expect(NetRouteClass.kind(address: "10.0.0.5") == .lan)
        #expect(NetRouteClass.kind(address: "172.20.1.1") == .lan)
        #expect(NetRouteClass.kind(address: "studio.local") == .lan)
        #expect(NetRouteClass.kind(address: "fe80::1") == .lan)
        #expect(NetRouteClass.kind(address: "127.0.0.1:7443") == .local)
        #expect(NetRouteClass.kind(address: "wss://relay.example.com/x") == .internet)
        #expect(NetRouteClass.title(route: .relayViaHub, address: nil, hubAddress: "100.100.1.1") == "Relay · via Mac")
        #expect(NetRouteClass.title(route: .viaHub, address: nil, hubAddress: "100.100.1.1") == "Tailscale · via Mac")
        #expect(NetRouteClass.title(route: .direct, address: "192.168.1.9", hubAddress: nil) == "LAN · direct")
    }

    /// A hub link through the device's own node (route word `tailnet`) is named apart from the system's
    /// Tailscale, though its address is a tailnet address either way.
    @Test func theDevicesOwnNodeIsNamedApart() {
        #expect(NetRouteClass.kind(link: "tailnet", address: "100.100.1.1:7443") == .tailnet)
        #expect(NetRouteClass.kind(link: "tls", address: "100.100.1.1:7443") == .tailscale)
        #expect(NetRouteClass.kind(link: nil, address: "192.168.1.9") == .lan)
        #expect(NetRouteClass.title(route: .direct, address: "100.100.1.1", hubAddress: nil, link: "tailnet") == "Tailscale (Yahui) · direct")
        #expect(NetRouteClass.title(route: .viaHub, address: nil, hubAddress: "100.100.1.1", link: "tailnet") == "Tailscale (Yahui) · via Mac")
        #expect(NetRouteClass.title(route: .relayViaHub, address: nil, hubAddress: "100.100.1.1", link: "tailnet") == "Relay · via Mac")
        // A machine's route takes the link of the hub it goes through.
        let hubs = [HubInfo(index: 0, gatewayId: "g0", connected: true, address: "192.168.1.9:7443", route: "tls"),
                    HubInfo(index: 1, gatewayId: "g1", connected: true, address: "100.100.1.1:7443", route: "tailnet")]
        let s = NetCapsuleStore(storage: MemoryStorage(), source: { nil }, context: { (hubs, []) })
        s.observe(machines: [MachineInfo(id: "m", label: "studio", reachable: true, route: .direct, routeAddress: "100.100.1.1", hubIndex: 1),
                             MachineInfo(id: "n", label: "lab", reachable: true, route: .direct, routeAddress: "100.100.1.2", hubIndex: 0)],
                  hubs: hubs, now: Date(timeIntervalSince1970: 1000))
        #expect(s.route(machineId: "m") == "Tailscale (Yahui) · direct")
        #expect(s.route(machineId: "n") == "Tailscale · direct")
        // Home with no machine routes yet: the first connected hub's link.
        let home = NetCapsuleStore(storage: MemoryStorage(), source: { nil }, context: { ([hubs[1]], []) })
        #expect(home.homeRoute == "Tailscale (Yahui)")
        // Settings › Machines, the hubs list.
        #expect(DeviceRoute.shown("100.100.1.1:7443", link: "tailnet") == "Tailscale (Yahui) · 100.100.1.1:7443")
        #expect(DeviceRoute.shown("100.100.1.1:7443", link: "tls") == "100.100.1.1:7443")
    }

    @Test func bytesAndRatesScale() {
        #expect(NetCapsuleFormat.bytes(0) == "0 B")
        #expect(NetCapsuleFormat.bytes(999) == "999 B")
        #expect(NetCapsuleFormat.bytes(3_200_000) == "3.2 MB")
        #expect(NetCapsuleFormat.bytes(410_000) == "410 KB")
        #expect(NetCapsuleFormat.rate(12_000) == "12 KB/s")
        #expect(NetCapsuleFormat.rate(1_500) == "1.5 KB/s")
    }

    @Test func offRunsNothing() async {
        let src = FakeSource(FakeStream([report(down: 1, up: 1, rateDown: 1, rateUp: 1)]))
        let s = NetCapsuleStore(storage: MemoryStorage(), source: { src }, context: { ([], []) })
        try? await Task.sleep(nanoseconds: 50_000_000)
        #expect(!s.enabled && !s.running && src.opened == 0)
        s.enabled = true
        #expect(s.running)
        for _ in 0..<50 where src.opened == 0 { try? await Task.sleep(nanoseconds: 20_000_000) }
        s.enabled = false
        #expect(!s.running && src.stream.closed)
    }

    @Test func countersAreSeparateAndLeaveDebugOut() async {
        let src = FakeSource(FakeStream([report(down: 5000, up: 300, rateDown: 2000, rateUp: 50, debug: 999_999)]))
        let s = NetCapsuleStore(storage: MemoryStorage(), source: { src },
                                context: { ([HubInfo(index: 0, gatewayId: "g1", connected: true, address: "100.100.1.1:7443", name: "Studio")], []) })
        s.enabled = true
        for _ in 0..<50 where s.hubs.isEmpty { try? await Task.sleep(nanoseconds: 20_000_000) }
        #expect(s.totalDown == 5000 && s.totalUp == 300)
        #expect(s.rateDown == 2000 && s.rateUp == 50)
        #expect(s.hubs.first?.lastMs == 12)
        #expect(s.hubs.first?.name == "Studio")
        s.enabled = false
    }

    @Test func roundTripsOverTheLastMinuteAndNoProbesWhenOff() async {
        var answer: Double = 12
        let machine = MachineInfo(id: "m", label: "studio", reachable: true, route: .direct, routeAddress: "100.100.1.1")
        let s = NetCapsuleStore(storage: MemoryStorage(), source: { nil }, context: { ([], [machine]) },
                                probe: { _ in answer })
        await s.probeOnce()
        #expect(s.probes == 0, "off: no probe")
        s.enabled = true
        s.paused = true   // the loop stays quiet; the test drives the probes with its clock
        var clock = Date(timeIntervalSince1970: 5000)
        for ms in [12.0, 30, 8, 20] {
            answer = ms
            await s.probeOnce(now: { clock })
            clock += 5
        }
        let l = s.latency("m")
        #expect(l == NetLatencyStats(last: 20, min: 8, median: 20, max: 30, count: 4))
        // Older than a minute drops out.
        clock += 70
        answer = 50
        await s.probeOnce(now: { clock })
        #expect(s.latency("m")?.count == 1 && s.latency("m")?.max == 50)
        // A route change keeps the round trip before it and takes the first one after it.
        s.observe(machines: [machine], hubs: [], now: clock)
        s.observe(machines: [MachineInfo(id: "m", label: "studio", reachable: true, route: .relayDirect)], hubs: [], now: clock + 1)
        #expect(s.lastChange["m"]?.msBefore == 50)
        answer = 90
        await s.probeOnce(now: { clock + 2 })
        #expect(s.lastChange["m"]?.msAfter == 90)
        s.enabled = false
        let n = s.probes
        await s.probeOnce()
        #expect(s.probes == n, "off again: no probe")
    }

    /// The library's links: rates from the wire totals' change, a route event with its unreachable
    /// time, and the three probes (hub, machine, relay leg) with "beyond the relay" as an estimate.
    @Test func theLibrarysLinksEventsAndProbes() async {
        final class FakeProbing: NetProbing, @unchecked Sendable {
            var links = ""
            var events = "[]"
            var pings: [String] = []
            func netLinksJSON() -> String { links }
            func netEventsJSON(after: UInt64) -> String { events }
            func pingHub(slot: UInt32) async -> Double? { pings.append("hub"); return 20 }
            func pingMachine(_ machineId: String) async -> Double? { pings.append("machine"); return 90 }
            func pingRelay(slot: UInt32) async -> Double? { pings.append("relay"); return 35 }
        }
        func links(rx: UInt64, tx: UInt64) -> String {
            #"{"taken_at_unix_ms":1,"slots":[{"index":0,"gateway_id":"g","connected":true,"route":"relay","address":"wss://relay.example.com/connect?token=secret","wire":{"rx":\#(rx),"tx":\#(tx)},"wire_total":{"rx":\#(rx),"tx":\#(tx)},"rtt":{}}],"machines":[],"last_event":3}"#
        }
        let fake = FakeProbing()
        let machine = MachineInfo(id: "m", label: "studio", reachable: true, route: .relayViaHub)
        let s = NetCapsuleStore(storage: MemoryStorage(), source: { nil }, context: { ([HubInfo(index: 0, gatewayId: "g", connected: true)], [machine]) },
                                probing: { fake })
        let t0 = Date(timeIntervalSince1970: 7000)
        s.apply(NetLinks.decode(links(rx: 1000, tx: 100))!, events: [], now: t0)
        s.apply(NetLinks.decode(links(rx: 3000, tx: 300))!, events: NetLinkEvent.decode(
            #"[{"seq":3,"at_unix_ms":7001000,"kind":"machine","machine_id":"m","from":{"kind":"direct","address":"100.100.1.1"},"to":{"kind":"relay_via_hub"},"unreachable_ms":2400}]"#),
                now: t0.addingTimeInterval(1))
        #expect(s.rateDown == 2000 && s.rateUp == 200)
        #expect(s.totalDown == 3000 && s.totalUp == 300)
        #expect(s.lastChange["m"]?.from == "Tailscale · direct" && s.lastChange["m"]?.to == "Relay · via Mac")
        #expect(s.lastChange["m"]?.unreachableMs == 2400)
        // Copy: the relay as host:port only (no path, no token).
        #expect(s.summary.contains("relay.example.com:443") && !s.summary.contains("secret"))
        s.enabled = true
        s.paused = true
        await s.probeOnce()
        #expect(fake.pings == ["hub", "relay", "machine"])
        #expect(s.hubLatency(slot: 0)?.last == 20 && s.relayLeg(slot: 0)?.last == 35)
        #expect(s.beyondRelay("m") == 55)
        s.enabled = false
        fake.pings = []
        await s.probeOnce()
        #expect(fake.pings.isEmpty, "off: no probe")
    }

    @Test func aRouteChangeIsRecordedWithTheGap() {
        let s = NetCapsuleStore(storage: MemoryStorage(), source: { nil }, context: { ([], []) })
        let t0 = Date(timeIntervalSince1970: 1000)
        let hub = [HubInfo(index: 0, gatewayId: "g", connected: true, address: "100.100.1.1")]
        s.observe(machines: [MachineInfo(id: "m", label: "studio", reachable: true, route: .direct, routeAddress: "100.100.1.1")], hubs: hub, now: t0)
        #expect(s.route(machineId: "m") == "Tailscale · direct")
        let f0 = s.flash
        s.observe(machines: [MachineInfo(id: "m", label: "studio", reachable: false)], hubs: hub, now: t0.addingTimeInterval(1))
        s.observe(machines: [MachineInfo(id: "m", label: "studio", reachable: true, route: .relayDirect)], hubs: hub, now: t0.addingTimeInterval(3.5))
        let c = s.lastChange["m"]
        #expect(c?.from == "Tailscale · direct" && c?.to == "Relay · direct")
        #expect(c?.unreachableMs == 2500)
        #expect(s.flash == f0 + 1)
        #expect(s.summary.contains("Tailscale · direct → Relay · direct"))
    }
}
