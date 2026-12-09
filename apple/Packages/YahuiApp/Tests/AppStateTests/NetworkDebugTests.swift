import Foundation
import Testing
@testable import AppState

/// The synthetic report of protocol/network-debug.md; a Rust test
/// (yahui-client `network::tests`) checks it is exactly what the core emits.
private func exampleJSON() throws -> String {
    var url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    for _ in 0..<5 { url.deleteLastPathComponent() }
    return try String(contentsOf: url.appendingPathComponent("protocol/network-debug-example.json"), encoding: .utf8)
}

private func example() throws -> NetReport { try NetReport.decode(try exampleJSON()) }

private final class FakeStream: NetworkDebugStream, @unchecked Sendable {
    private let lock = NSLock()
    private var queue: [String]
    private var closedFlag = false
    private var resetCount = 0

    init(_ queue: [String]) { self.queue = queue }

    var closed: Bool { lock.withLock { closedFlag } }
    var resets: Int { lock.withLock { resetCount } }

    func push(_ json: String) { lock.withLock { queue.append(json) } }

    func next() async -> String? {
        while true {
            let (item, done): (String?, Bool) = lock.withLock {
                if closedFlag { return (nil, true) }
                return queue.isEmpty ? (nil, false) : (queue.removeFirst(), false)
            }
            if done { return nil }
            if let item { return item }
            try? await Task.sleep(for: .milliseconds(5))
        }
    }

    func reset() async throws { lock.withLock { resetCount += 1 } }
    func close() { lock.withLock { closedFlag = true } }
}

private final class FakeSource: NetworkDebugSource, @unchecked Sendable {
    let json: String
    private(set) var streams: [FakeStream] = []
    init(_ json: String) { self.json = json }
    func openNetworkDebug(intervalMs: UInt32) -> any NetworkDebugStream {
        let s = FakeStream([json])
        streams.append(s)
        return s
    }
}

@MainActor
private func until(_ what: String, _ f: () -> Bool) async {
    for _ in 0..<400 {
        if f() { return }
        try? await Task.sleep(for: .milliseconds(5))
    }
    Issue.record("timed out waiting for \(what)")
}

@Suite("Network Debug") @MainActor
struct NetworkDebugTests {
    @Test func reportDecodesWithEveryLink() throws {
        let r = try example()
        #expect(r.hubs.count == 1)
        let h = r.hubs[0]
        #expect(h.route == "local_socket" && h.connected)
        #expect(h.traffic.latency == "round_trip")
        #expect(h.traffic.purposes.map(\.purpose) == ["catalog", "terminal_input", "debug"])
        #expect(h.traffic.purposes[0].inbound.bytes == 8000)
        #expect(h.traffic.purposes[0].requests?.p95Us == 2000)
        let hub = try #require(h.hub)
        #expect(hub.clients.filter(\.requester).map(\.id) == ["conn-1"])
        #expect(hub.sources.map(\.label) == ["box", "far"])
        let src = try #require(hub.sources[0].source)
        #expect(src.connections.first(where: \.thisLink)?.id == "conn-3")
        #expect(src.herdr.latency == "call")
        #expect(r.coverage.note.contains("not OS network usage"))
    }

    @Test func sectionsPerHubAndMachine() throws {
        let s = NetworkDebugRows.sections(try example(), hideOwn: true)
        #expect(s.map(\.title) == ["This app ↔ Hub", "box", "far"])
        #expect(s[0].links.map(\.title) == ["App ↔ Hub", "App ↔ Hub", "Device dev_phone (TLS)"])
        #expect(s[0].links[0].detail == "measured by this app · latency: round trip")
        #expect(s[0].links[1].detail == "measured by the hub · no latency on this side")
        #expect(s[1].subtitle == "ssh · online" && s[1].health == .ok)
        #expect(s[1].links.map(\.title) == ["Hub ↔ Source", "Hub ↔ Source", "Other connection conn-9", "Source ↔ Herdr (local, not network)"])
        #expect(s[1].links.map(\.network) == [true, true, true, false])
        #expect(s[1].links[3].purposes.map(\.purpose) == ["catalog", "screen"])
        #expect(s[1].links[3].figures.requests == 10)
        #expect(s[2].health == .down && s[2].note == "ssh: connection refused")
        #expect(s[2].links.count == 1 && s[2].links[0].purposes.isEmpty)
    }

    @Test func ownTrafficIsLeftOutOfEveryNumberWhenHidden() throws {
        let r = try example()
        let hidden = NetworkDebugRows.sections(r, hideOwn: true)
        let app = hidden[0].links[0]
        #expect(app.purposes.map(\.purpose) == ["catalog", "terminal_input"])
        #expect(app.figures.totalIn == NetFlow(bytes: 8100, messages: 4))
        #expect(app.figures.totalOut == NetFlow(bytes: 800, messages: 4))
        #expect(app.figures.requests == 4 && app.figures.errors == 1)
        #expect(app.figures.avgMs == 1.15)
        #expect(app.figures.p95Ms == 2.0)
        // Rates: bytes over the window's complete seconds.
        #expect(app.figures.rateIn[0] == 0)
        #expect(app.figures.rateIn[1] == 100)
        #expect(abs((app.figures.rateIn[2] ?? 0) - 270) < 1e-9)
        #expect(hidden[0].links[1].figures.totalOut.bytes == 8000)
        #expect(hidden[1].links[0].figures.totalIn.bytes == 7000)

        let shown = NetworkDebugRows.sections(r, hideOwn: false)
        let all = shown[0].links[0]
        #expect(all.purposes.map(\.purpose) == ["catalog", "terminal_input", "debug"])
        #expect(all.purposes[2].title == "Network Debug (own)")
        #expect(all.figures.totalIn.bytes == 58100)
        #expect(all.figures.requests == 14)
        #expect(all.figures.rateIn[1] == 2100)
        #expect(shown[1].links[0].figures.totalIn.bytes == 16000)
    }

    @Test func toggleRebuildsAndCopyTextFollowsIt() throws {
        let m = NetworkDebugModel()
        #expect(m.hideOwnTraffic, "hidden by default")
        m.apply(json: try exampleJSON())
        #expect(m.status == .live)
        #expect(m.sections.count == 3)
        #expect(m.sections[0].links[0].figures.totalIn.bytes == 8100)
        var text = m.copyText()
        #expect(text.contains("Application bytes, not OS network usage"))
        #expect(text.contains("hidden from every number"))
        #expect(!text.contains("Network Debug (own)"))
        #expect(text.contains("Source ↔ Herdr (local, not network)"))
        #expect(text.contains("TLS records"))
        m.hideOwnTraffic = false
        #expect(m.sections[0].links[0].figures.totalIn.bytes == 58100)
        text = m.copyText()
        #expect(text.contains("Network Debug (own)"))
        #expect(text.contains("included and shown as its own category"))
    }

    @Test func formatting() {
        #expect(NetFormat.bytes(0) == "0 B")
        #expect(NetFormat.bytes(512) == "512 B")
        #expect(NetFormat.bytes(1536) == "1.5 KB")
        #expect(NetFormat.bytes(20 * 1024 * 1024) == "20 MB")
        #expect(NetFormat.rate(nil) == "–")
        #expect(NetFormat.rate(2048) == "2.0 KB/s")
        #expect(NetFormat.ms(nil) == "–")
        #expect(NetFormat.ms(0.42) == "0.42 ms")
        #expect(NetFormat.ms(12.4) == "12 ms")
        #expect(NetFormat.ms(1500) == "1.5 s")
    }

    @Test func feedLifecyclePauseResumeResetAndStop() async throws {
        let json = try exampleJSON()
        let src = FakeSource(json)
        let m = NetworkDebugModel()
        m.start(source: src)
        await until("first report") { m.status == .live }
        #expect(m.sections.count == 3)
        #expect(src.streams.count == 1)

        // Pause: the shown numbers stay, the feed is closed (no polling).
        m.setPaused(true)
        #expect(m.paused && src.streams[0].closed)
        #expect(m.sections.count == 3)
        await m.reset()
        #expect(src.streams[0].resets == 0, "no reset while paused (no feed)")

        // Resume: a new feed.
        m.setPaused(false)
        #expect(src.streams.count == 2)
        await until("live again") { m.status == .live }
        await m.reset()
        #expect(src.streams[1].resets == 1)

        // Closing the window closes the feed.
        m.stop()
        #expect(src.streams[1].closed)
        #expect(m.status == .idle)
    }

    @Test func noSourceSaysUnavailable() {
        let m = NetworkDebugModel()
        m.start(source: nil)
        #expect(m.status == .unavailable)
        m.apply(json: "{")
        if case .failed = m.status {} else { Issue.record("an unreadable report is reported: \(m.status)") }
    }
}
