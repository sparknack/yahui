import Foundation
import Observation

// The iPhone's network debug capsule: the route in use (LAN, Tailscale, Relay;
// "via Mac" through the hub), live throughput down and up, and totals, from the same report Network
// Debug reads (`NetworkDebugSource`, one report a second). Off by default; off means no feed and no
// task at all. Foundation only (tested with the other stores).
//
// The numbers are the bytes of the protocol's frames the client counts per hub link (all purposes but
// Network Debug's own); TLS record overhead is not in them.

// MARK: - Route

/// What kind of path an address is on. `tailscale` is a tailnet address reached through the system (the
/// Tailscale app's VPN); `tailnet` a link through the device's own node (route word `tailnet`, 02.09).
public enum NetPathKind: String, Equatable, Sendable {
    case lan, tailscale, tailnet, relay, local, internet

    public var title: String {
        switch self {
        case .lan: "LAN"
        case .tailscale: "Tailscale"
        case .tailnet: "Tailscale (Yahui)"
        case .relay: "Relay"
        case .local: "Local"
        case .internet: "Internet"
        }
    }
}

public enum NetRouteClass {
    /// The kind of an address (`host`, `host:port`, `[v6]:port`, a URL): Tailscale for 100.64.0.0/10,
    /// fd7a:115c:a1e0::/48 or a `*.ts.net` name; LAN for private and link-local ranges and `.local`
    /// names; Local for loopback; else Internet.
    public static func kind(address: String?) -> NetPathKind? {
        guard var h = address?.trimmingCharacters(in: .whitespaces).lowercased(), !h.isEmpty else { return nil }
        if let r = h.range(of: "://") { h = String(h[r.upperBound...]) }
        if let s = h.firstIndex(of: "/") { h = String(h[..<s]) }
        if h.hasPrefix("[") {
            if let e = h.firstIndex(of: "]") { h = String(h[h.index(after: h.startIndex)..<e]) }
        } else if h.filter({ $0 == ":" }).count == 1, let c = h.firstIndex(of: ":") {
            h = String(h[..<c])
        }
        if h == "localhost" || h == "::1" || h.hasPrefix("127.") { return .local }
        if h.hasSuffix(".ts.net") || h.hasSuffix(".ts.net.") { return .tailscale }
        if h.hasSuffix(".local") || h.hasSuffix(".local.") { return .lan }
        let v4 = h.split(separator: ".").compactMap { UInt8($0) }
        if v4.count == 4 && h.split(separator: ".").count == 4 {
            let (a, b) = (v4[0], v4[1])
            if a == 100 && (64...127).contains(b) { return .tailscale }
            if a == 10 || (a == 172 && (16...31).contains(b)) || (a == 192 && b == 168) || (a == 169 && b == 254) { return .lan }
            return .internet
        }
        if h.contains(":") {
            if h.hasPrefix("fd7a:115c:a1e0:") { return .tailscale }
            if h.hasPrefix("fe8") || h.hasPrefix("fe9") || h.hasPrefix("fea") || h.hasPrefix("feb") || h.hasPrefix("fc") || h.hasPrefix("fd") {
                return .lan
            }
            return .internet
        }
        return .internet
    }

    /// The path of a hub link: the device's own node for the route word `tailnet`, else by its address.
    public static func kind(link: String?, address: String?) -> NetPathKind? {
        link == "tailnet" ? .tailnet : kind(address: address)
    }

    /// The capsule's words for a machine's route: "Tailscale · direct", "Relay · via Mac", "LAN · via Mac".
    /// `link`: the route word of the hub link the route goes through ("Tailscale (Yahui) · direct").
    public static func title(route: MachineRouteKind?, address: String?, hubAddress: String?, link: String? = nil) -> String? {
        guard let route else { return kind(link: link, address: address ?? hubAddress).map(\.title) }
        let via = route == .viaHub || route == .relayViaHub
        let path: String
        switch route {
        case .relayDirect, .relayViaHub: path = NetPathKind.relay.title
        case .viaHub: path = (kind(link: link, address: hubAddress ?? address) ?? .internet).title
        case .direct: path = (kind(link: link, address: address) ?? .internet).title
        }
        return path + (via ? " · via Mac" : " · direct")
    }
}

// MARK: - Formatting

public enum NetCapsuleFormat {
    /// Bytes, auto-scaled (B, KB, MB, GB; 1000s), one decimal under 10.
    public static func bytes(_ n: UInt64) -> String { scaled(Double(n), unit: "") }
    /// A rate in bytes per second.
    public static func rate(_ n: Double) -> String { scaled(max(0, n), unit: "/s") }

    static func scaled(_ v: Double, unit: String) -> String {
        let steps = ["B", "KB", "MB", "GB", "TB"]
        var x = v, i = 0
        while x >= 1000 && i < steps.count - 1 { x /= 1000; i += 1 }
        let num = i == 0 ? String(Int(x.rounded())) : (x < 10 ? String(format: "%.1f", x) : String(Int(x.rounded())))
        return "\(num) \(steps[i])\(unit)"
    }
}

// MARK: - Store

/// One hub's numbers.
public struct NetCapsuleHub: Equatable, Sendable, Identifiable {
    public var id: Int { index }
    public var index: Int
    public var name: String
    public var address: String?
    public var connected: Bool
    public var rateDown: Double
    public var rateUp: Double
    public var totalDown: UInt64
    public var totalUp: UInt64
    /// The last request round trip (ms), the hub's latest `hub.ping` and requests alike.
    public var lastMs: Double?
    /// `tls`, `relay` or `local_socket` (from the library's links; nil from Network Debug's report).
    public var route: String? = nil
}

/// A machine's route changing (from → to), when, how long it was unreachable in between, and its
/// round trip just before and just after.
public struct NetRouteChange: Equatable, Sendable {
    public var machine: String
    public var from: String?
    public var to: String?
    public var at: Date
    public var unreachableMs: Int?
    public var msBefore: Double?
    public var msAfter: Double?
}

/// Round trips over the last minute (ms).
public struct NetLatencyStats: Equatable, Sendable {
    public var last: Double
    public var min: Double
    public var median: Double
    public var max: Double
    public var count: Int
}

@MainActor @Observable public final class NetCapsuleStore {
    public static let storageKey = "yahui.networkDebugCapsule"

    /// Settings › Network debug (default off).
    public var enabled: Bool {
        didSet {
            guard enabled != oldValue else { return }
            storage.save(enabled, forKey: Self.storageKey)
            if enabled { start(); startProbes() } else { stop() }
        }
    }
    public private(set) var hubs: [NetCapsuleHub] = []
    /// Per machine id: its route's words now.
    public private(set) var routes: [String: String] = [:]
    public private(set) var lastChange: [String: NetRouteChange] = [:]
    /// Bumped when a route changes (the capsule flashes).
    public private(set) var flash = 0
    public private(set) var since = Date()
    /// Whether a feed is open (tests: off means none).
    public var running: Bool { task != nil }

    @ObservationIgnored private let storage: PreferenceStorage
    @ObservationIgnored private let source: @MainActor () -> (any NetworkDebugSource)?
    @ObservationIgnored private let context: @MainActor () -> (hubs: [HubInfo], machines: [MachineInfo])
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var stream: (any NetworkDebugStream)?
    @ObservationIgnored private var unreachableSince: [String: Date] = [:]
    /// Each machine's last route seen (kept while it is unreachable).
    @ObservationIgnored private var lastRoute: [String: String] = [:]
    /// The routed round trip to a machine (ms; nil when it did not answer): a request its source answers.
    @ObservationIgnored private let probe: (@MainActor (String) async -> Double?)?
    /// The library's links, events and probes (wire bytes, hub / machine / relay round trips).
    @ObservationIgnored private let probing: @MainActor () -> (any NetProbing)?
    @ObservationIgnored private var lastWire: [UInt32: (at: Date, rx: UInt64, tx: UInt64)] = [:]
    @ObservationIgnored private var lastEventSeq: UInt64 = 0
    @ObservationIgnored private var probeTask: Task<Void, Never>?
    /// Per machine: (when, ms) over the last minute.
    public private(set) var samples: [String: [(at: Date, ms: Double)]] = [:]
    /// The app is in the background: no probes (the feed's own cadence follows the hub).
    public var paused = false {
        didSet { if paused != oldValue && enabled { paused ? stopProbes() : startProbes() } }
    }
    public static let probeEvery: TimeInterval = 5
    /// Probes made (tests: none while off).
    public private(set) var probes = 0

    public init(storage: PreferenceStorage, source: @escaping @MainActor () -> (any NetworkDebugSource)?,
                context: @escaping @MainActor () -> (hubs: [HubInfo], machines: [MachineInfo]),
                probe: (@MainActor (String) async -> Double?)? = nil,
                probing: @escaping @MainActor () -> (any NetProbing)? = { nil }) {
        self.storage = storage; self.source = source; self.context = context; self.probe = probe; self.probing = probing
        enabled = storage.load(Bool.self, forKey: Self.storageKey) ?? false
        if enabled { start(); startProbes() }
    }

    /// The words of the route to `machineId` (a pane's machine).
    public func route(machineId: String?) -> String? {
        if let m = machineId { return routes[m] }
        return nil
    }

    /// Home: the hubs' routes in one line ("Tailscale", "2 hubs · Relay": the most indirect one).
    public var homeRoute: String? {
        let ctx = context()
        let titles = ctx.machines.compactMap { routes[$0.id] }
        guard let worst = titles.max(by: { rank($0) < rank($1) }) else {
            return ctx.hubs.first(where: \.connected).flatMap { NetRouteClass.kind(link: $0.route, address: $0.address)?.title }
        }
        let n = ctx.hubs.filter(\.connected).count
        return n > 1 ? "\(n) hubs · \(worst)" : worst
    }

    private func rank(_ t: String) -> Int { (t.contains("Relay") ? 2 : 0) + (t.contains("via Mac") ? 1 : 0) }

    public var rateDown: Double { hubs.reduce(0) { $0 + $1.rateDown } }
    public var rateUp: Double { hubs.reduce(0) { $0 + $1.rateUp } }
    public var totalDown: UInt64 { hubs.reduce(0) { $0 + $1.totalDown } }
    public var totalUp: UInt64 { hubs.reduce(0) { $0 + $1.totalUp } }

    /// The popover's summary as text (Copy).
    public var summary: String {
        var lines = ["Yahui network · since \(ISO8601DateFormatter().string(from: since))",
                     "↓ \(NetCapsuleFormat.rate(rateDown)) ↑ \(NetCapsuleFormat.rate(rateUp)) · total ↓ \(NetCapsuleFormat.bytes(totalDown)) ↑ \(NetCapsuleFormat.bytes(totalUp))"]
        for h in hubs {
            lines.append("hub \(h.name): \(h.connected ? "connected" : "away") \(NetDebugFormat.hostPort(h.address) ?? "") · ↓ \(NetCapsuleFormat.rate(h.rateDown)) ↑ \(NetCapsuleFormat.rate(h.rateUp)) · total ↓ \(NetCapsuleFormat.bytes(h.totalDown)) ↑ \(NetCapsuleFormat.bytes(h.totalUp))"
                         + (h.lastMs.map { String(format: " · %.0f ms", $0) } ?? ""))
        }
        for (m, r) in routes.sorted(by: { $0.key < $1.key }) {
            var line = "machine \(m): \(r)"
            if let c = lastChange[m] {
                line += " · changed \(c.from ?? "none") → \(c.to ?? "none") at \(ISO8601DateFormatter().string(from: c.at))"
                if let u = c.unreachableMs { line += ", unreachable \(u) ms" }
                if let b = c.msBefore { line += String(format: ", %.0f ms before", b) }
                if let a = c.msAfter { line += String(format: ", %.0f ms after", a) }
            }
            if let l = latency(m) {
                line += String(format: " · round trip %.0f ms (min %.0f, median %.0f, max %.0f over the last minute)", l.last, l.min, l.median, l.max)
            }
            lines.append(line)
        }
        lines.append("Probes: one small request to each reachable machine every 5 s while on (about 720 messages an hour per machine; on a relay route each counts as relayed messages).")
        return lines.joined(separator: "\n")
    }

    private func start() {
        guard task == nil else { return }
        since = Date()
        // The client can come later (pairing, a restart of the connection): wait for it, and open the
        // feed again when it ends. Only while on: `stop` cancels this task.
        task = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                // The library's own links (wire bytes, probes, route events): read once a second, no I/O.
                if let p = self.probing() {
                    if let l = NetLinks.decode(p.netLinksJSON()) { self.apply(l, events: NetLinkEvent.decode(p.netEventsJSON(after: self.lastEventSeq))) }
                    try? await Task.sleep(nanoseconds: 1_000_000_000)
                    continue
                }
                if let src = self.source() {
                    let s = src.openNetworkDebug(intervalMs: 1000)
                    self.stream = s
                    while let json = await s.next() {
                        if Task.isCancelled { return }
                        if let r = try? NetReport.decode(json) { self.apply(r) }
                    }
                }
                try? await Task.sleep(nanoseconds: 1_000_000_000)
            }
        }
    }

    private func stop() {
        task?.cancel(); task = nil
        stream?.close(); stream = nil
        hubs = []
        stopProbes()
    }

    private func startProbes() {
        guard probeTask == nil, probe != nil || probing() != nil, !paused else { return }
        probeTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.probeOnce()
                try? await Task.sleep(nanoseconds: UInt64(Self.probeEvery * 1_000_000_000))
            }
        }
    }

    private func stopProbes() { probeTask?.cancel(); probeTask = nil }

    /// One probe of every reachable machine (tests call it with their clock).
    public func probeOnce(now: @MainActor () -> Date = Date.init) async {
        guard enabled else { return }
        if let p = probing() {
            // Hub (app ↔ hub), each machine (app ↔ machine, `source.ping`), the relay leg on relay routes.
            for h in hubs where h.connected {
                probes += 1
                if let ms = await p.pingHub(slot: UInt32(h.index)) { record("hub:\(h.index)", ms: ms, at: now()) }
                if h.route == "relay" {
                    probes += 1
                    if let ms = await p.pingRelay(slot: UInt32(h.index)) { record("relay:\(h.index)", ms: ms, at: now()) }
                }
            }
            for m in context().machines where m.reachable {
                probes += 1
                if let ms = await p.pingMachine(m.id) { record(m.id, ms: ms, at: now()) }
            }
            return
        }
        guard let probe else { return }
        for m in context().machines where m.reachable {
            probes += 1
            guard let ms = await probe(m.id) else { continue }
            record(m.id, ms: ms, at: now())
        }
    }

    /// The library's links: wire bytes (rates from the totals' change), the slots, the route events.
    public func apply(_ l: NetLinks, events: [NetLinkEvent], now: Date = Date()) {
        let ctx = context()
        hubs = l.slots.map { s in
            let info = ctx.hubs.first { $0.index == Int(s.index) }
            var down = 0.0, up = 0.0
            if let last = lastWire[s.index] {
                let dt = now.timeIntervalSince(last.at)
                if dt > 0.2 {
                    down = Double(s.wireTotal.rx &- last.rx) / dt
                    up = Double(s.wireTotal.tx &- last.tx) / dt
                }
            }
            lastWire[s.index] = (now, s.wireTotal.rx, s.wireTotal.tx)
            return NetCapsuleHub(index: Int(s.index), name: info?.name ?? s.gatewayId, address: s.address ?? info?.address,
                                 connected: s.connected, rateDown: down, rateUp: up,
                                 totalDown: s.wireTotal.rx, totalUp: s.wireTotal.tx, lastMs: s.rtt.hub?.ms, route: s.route)
        }
        observe(machines: ctx.machines, hubs: ctx.hubs, now: now)
        // The library saw the route change (and how long it was unreachable): its numbers win.
        let hubAddress = ctx.hubs.first(where: \.connected)?.address
        // Each slot's route word now (`tailnet`: the device's own node).
        let links = Dictionary(l.slots.map { ($0.index, $0.route ?? "") }, uniquingKeysWith: { a, _ in a })
        for e in events where e.kind == "machine" {
            lastEventSeq = max(lastEventSeq, e.seq)
            guard let m = e.machineId else { continue }
            let from = NetRouteClass.title(e.from, hubAddress: hubAddress, link: e.from?.hub.flatMap { links[$0] })
            let to = NetRouteClass.title(e.to, hubAddress: hubAddress, link: e.to?.hub.flatMap { links[$0] })
            guard from != to || e.unreachableMs != nil else { continue }
            let label = ctx.machines.first { $0.id == m }?.name ?? L10n.t("common.unknownMachine")
            lastChange[m] = NetRouteChange(machine: label, from: from, to: to, at: Date(timeIntervalSince1970: Double(e.atUnixMs) / 1000),
                                           unreachableMs: e.unreachableMs.map { Int($0) }, msBefore: samples[m]?.last?.ms, msAfter: nil)
            if from != to { flash += 1 }
        }
        for e in events { lastEventSeq = max(lastEventSeq, e.seq) }
    }

    /// The relay leg's round trip of a hub slot (relay routes), and "beyond the relay" for a machine
    /// reached through it: the machine's round trip less that leg (an estimate).
    public func relayLeg(slot: Int) -> NetLatencyStats? { latency("relay:\(slot)") }
    public func hubLatency(slot: Int) -> NetLatencyStats? { latency("hub:\(slot)") }
    public func beyondRelay(_ machine: String) -> Double? {
        guard let m = latency(machine)?.last,
              let leg = hubs.filter({ $0.route == "relay" }).compactMap({ relayLeg(slot: $0.index)?.last }).min() else { return nil }
        return max(0, m - leg)
    }

    func record(_ machine: String, ms: Double, at: Date) {
        var list = samples[machine] ?? []
        list.append((at, ms))
        list.removeAll { at.timeIntervalSince($0.at) > 60 }
        samples[machine] = list
        // The first answer after a route change is its "after".
        if var c = lastChange[machine], c.msAfter == nil, at >= c.at { c.msAfter = ms; lastChange[machine] = c }
    }

    /// A machine's round trips over the last minute.
    public func latency(_ machine: String?) -> NetLatencyStats? {
        guard let m = machine, let l = samples[m], let last = l.last else { return nil }
        let v = l.map(\.ms).sorted()
        return NetLatencyStats(last: last.ms, min: v.first!, median: v[v.count / 2], max: v.last!, count: v.count)
    }

    /// One report (and the machines' routes now).
    public func apply(_ r: NetReport, now: Date = Date()) {
        let ctx = context()
        hubs = r.hubs.map { h in
            let parts = h.traffic.purposes.filter { $0.purpose != NetPurpose.debug.rawValue }
            let f = NetFigures(parts)
            let info = ctx.hubs.first { $0.index == Int(h.index) }
            let last = parts.compactMap(\.requests).filter { $0.count > 0 }.map { Double($0.lastUs) / 1000 }.max()
            return NetCapsuleHub(index: Int(h.index), name: info?.name ?? h.gatewayId, address: info?.address, connected: h.connected,
                                 rateDown: f.rateIn[0] ?? 0, rateUp: f.rateOut[0] ?? 0,
                                 totalDown: f.totalIn.bytes, totalUp: f.totalOut.bytes, lastMs: last)
        }
        observe(machines: ctx.machines, hubs: ctx.hubs, now: now)
    }

    /// The machines' routes: a change of words is recorded (from → to, when, how long unreachable).
    public func observe(machines: [MachineInfo], hubs: [HubInfo], now: Date = Date()) {
        let hubAddress = hubs.first(where: \.connected)?.address
        for m in machines {
            let link = m.hubIndex.flatMap { i in hubs.first { $0.index == i }?.route }
            let t = m.reachable ? NetRouteClass.title(route: m.route, address: m.routeAddress, hubAddress: hubAddress, link: link) : nil
            if t == nil { if unreachableSince[m.id] == nil { unreachableSince[m.id] = now } }
            let old = routes[m.id]
            if old != t {
                if let t {
                    let gap = unreachableSince[m.id].map { Int(now.timeIntervalSince($0) * 1000) }
                    let from = lastRoute[m.id]
                    if from != nil && (from != t || gap != nil) {
                        lastChange[m.id] = NetRouteChange(machine: m.name, from: from, to: t, at: now, unreachableMs: gap,
                                                          msBefore: samples[m.id]?.last?.ms, msAfter: nil)
                        if from != t { flash += 1 }
                    }
                    unreachableSince[m.id] = nil
                    routes[m.id] = t
                    lastRoute[m.id] = t
                } else {
                    routes[m.id] = nil
                }
            }
        }
    }
}
